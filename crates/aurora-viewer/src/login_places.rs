//! Per-account last visited scene, captured without the interface.
//! Resize/PNG work runs off the frame thread; complete files publish atomically.
use crate::login_accounts::{Account, LastPlace, Remembered};
use egui::{ColorImage, Context, TextureHandle};
use std::collections::HashMap;
use std::sync::Arc;

struct Ready {
    place: LastPlace,
    account: Option<(String, String)>,
    image: ColorImage,
}

#[derive(Default)]
pub struct Cache {
    textures: HashMap<uuid::Uuid, TextureHandle>,
    /// Pictures on their way to the login screen, which alone takes them:
    /// a capture's carries its account ([`Account::key`]).
    pending: Vec<(Option<(String, String)>, crossbeam_channel::Receiver<Ready>)>,
}

fn path(account: &Account, image: uuid::Uuid) -> Option<std::path::PathBuf> {
    Some(crate::settings::account_dir(&account.agent?).join(format!("login-place-{image}.png")))
}

/// The picture a file of an account's folder is, by its name ([`path`]).
fn image_of(name: &std::ffi::OsStr) -> Option<uuid::Uuid> {
    name.to_str()?.strip_prefix("login-place-")?.strip_suffix(".png")?.parse().ok()
}

/// Delete the pictures of `folder` that no account of the catalogue shows
/// any more: the one just replaced, and those left by the versions that
/// deleted only the first picture of a session.
fn remove_unused(folder: &std::path::Path, accounts: &[Account]) {
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    let mut removed = 0;
    for file in files.flatten() {
        let Some(image) = image_of(&file.file_name()) else {
            continue;
        };
        let shown = accounts
            .iter()
            .any(|account| account.last_place.as_ref().is_some_and(|place| place.image == image));
        if !shown && std::fs::remove_file(file.path()).is_ok() {
            removed += 1;
        }
    }
    if removed > 1 {
        log::info!("login screen: {removed} unused place pictures removed");
    }
}

fn thumbnail(w: u32, h: u32, pixels: &[u8]) -> Option<image::RgbaImage> {
    if w == 0 || h == 0 || pixels.len() != (w as usize).checked_mul(h as usize)?.checked_mul(4)? {
        return None;
    }
    let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w, h, pixels)?;
    let scale = (512.0 / w as f32).min(288.0 / h as f32).min(1.0);
    Some(image::imageops::resize(
        &view,
        (w as f32 * scale).round().max(1.0) as u32,
        (h as f32 * scale).round().max(1.0) as u32,
        image::imageops::FilterType::Triangle,
    ))
}

impl Cache {
    pub fn get(&self, place: &LastPlace) -> Option<&TextureHandle> {
        self.textures.get(&place.image)
    }

    pub fn load(&mut self, accounts: &[Account]) {
        let accounts: Vec<_> = accounts
            .iter()
            .filter(|account| {
                account
                    .last_place
                    .as_ref()
                    .is_some_and(|place| !self.textures.contains_key(&place.image))
            })
            .cloned()
            .collect();
        if accounts.is_empty() {
            return;
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        self.pending.push((None, rx));
        rayon::spawn(move || {
            for account in accounts {
                let Some(place) = account.last_place else {
                    continue;
                };
                let Some(agent) = account.agent else {
                    continue;
                };
                let Ok(bytes) = std::fs::read(crate::settings::account_dir(&agent).join(format!("login-place-{}.png", place.image))) else {
                    continue;
                };
                if bytes.len() > 1024 * 1024 {
                    continue;
                }
                let Ok(mut reader) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() else {
                    continue;
                };
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(512);
                limits.max_image_height = Some(512);
                limits.max_alloc = Some(2 * 1024 * 1024);
                reader.limits(limits);
                let Ok(image) = reader.decode() else {
                    continue;
                };
                let rgba = image.to_rgba8();
                let image = ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                let _ = tx.send(Ready {
                    place,
                    account: None,
                    image,
                });
            }
        });
    }

    /// Keep the view as the account's last place, on the save thread of the
    /// account list (saves.rs): after the list's changes, one capture at a
    /// time, so none deletes a picture the next has not recorded yet; a
    /// closing viewer waits for it.
    pub fn capture(&mut self, account: Account, region: String, w: u32, h: u32, pixels: Arc<Vec<u8>>) {
        let place = LastPlace {
            region,
            image: uuid::Uuid::new_v4(),
        };
        let Some(target) = path(&account, place.image) else {
            return;
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        // the login screen shows only the last one: the pictures of the
        // teleports before it are not held in memory until then
        let key = account.key();
        self.pending.retain(|(of, _)| of.as_ref() != Some(&key));
        self.pending.push((Some(key), rx));
        crate::saves::change(crate::login_accounts::catalogue_path(), move || {
            let Some(small) = thumbnail(w, h, &pixels) else {
                return;
            };
            let image = ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw());
            let mut bytes = std::io::Cursor::new(Vec::new());
            if image::DynamicImage::ImageRgba8(small)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .is_err()
            {
                return;
            }
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if crate::atomic_file::write(&target, &bytes.into_inner()).is_err() {
                return;
            }
            match crate::login_accounts::remember_place(&account, place.clone()) {
                Remembered::Saved(accounts) => {
                    if let Some(folder) = target.parent() {
                        remove_unused(folder, &accounts);
                    }
                }
                // the next capture removes what this one replaces
                Remembered::Owed => {}
                Remembered::Refused => {
                    let _ = std::fs::remove_file(target);
                    return;
                }
            }
            let _ = tx.send(Ready {
                account: Some(account.key()),
                place,
                image,
            });
        });
    }

    pub fn poll(&mut self, ctx: &Context, accounts: &mut [Account]) {
        self.pending.retain(|(_, rx)| {
            loop {
                match rx.try_recv() {
                    Ok(ready) => {
                        self.textures.insert(
                            ready.place.image,
                            ctx.load_texture(
                                format!("login-place-{}", ready.place.image),
                                ready.image,
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                        if let Some(key) = ready.account
                            && let Some(account) = accounts.iter_mut().find(|account| account.key() == key)
                        {
                            account.last_place = Some(ready.place);
                        }
                        ctx.request_repaint();
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => return true,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => return false,
                }
            }
        });
        self.textures.retain(|image, _| {
            accounts
                .iter()
                .any(|account| account.last_place.as_ref().is_some_and(|place| place.image == *image))
        });
    }

    /// Synthetic landscapes, without reading a saved scene or connecting a grid.
    pub fn preview(&mut self, ctx: &Context, p: &crate::theme::Palette, accounts: &mut [Account]) {
        for (index, account) in accounts.iter_mut().enumerate() {
            let place = LastPlace {
                region: format!("Example landscape {}", index + 1),
                image: uuid::Uuid::from_u128(index as u128 + 1),
            };
            let mut image = ColorImage::filled([256, 128], p.navy);
            for y in 0..128 {
                for x in 0..256 {
                    let ridge = 60.0 + (x as f32 / 28.0 + index as f32).sin() * 14.0;
                    image[(x, y)] = if (y as f32) < ridge {
                        p.indigo.lerp_to_gamma(p.violet_pale, 1.0 - y as f32 / 128.0)
                    } else {
                        p.navy.lerp_to_gamma(p.teal, (y as f32 - ridge) / 180.0)
                    };
                }
            }
            self.textures.insert(
                place.image,
                ctx.load_texture(format!("synthetic-place-{index}"), image, egui::TextureOptions::LINEAR),
            );
            account.last_place = Some(place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_thumbnail_bounds_and_invalid_pixels() {
        let pixels = vec![120; 1024 * 768 * 4];
        let image = thumbnail(1024, 768, &pixels).expect("synthetic scene");
        assert_eq!(image.dimensions(), (384, 288));
        assert!(thumbnail(0, 768, &pixels).is_none());
        assert!(thumbnail(1024, 768, &pixels[..16]).is_none());
    }

    /// The pictures in an account's folder.
    fn saved(folder: &std::path::Path) -> Vec<uuid::Uuid> {
        std::fs::read_dir(folder)
            .expect("account folder")
            .flatten()
            .filter_map(|file| image_of(&file.file_name()))
            .collect()
    }

    /// A session takes a picture at each teleport, all with the account as
    /// the login screen left it: one picture is left, the last, and the ones
    /// older versions left behind are gone.
    #[test]
    fn teleports_leave_one_picture_per_account() {
        let agent = uuid::Uuid::new_v4();
        let mut account = Account::from_settings(&crate::settings::Settings::default(), false, Some(agent));
        account.username = format!("synthetic-{agent}");
        crate::login_accounts::save(&mut Vec::new(), account.clone());
        let folder = crate::settings::account_dir(&agent);
        std::fs::create_dir_all(&folder).unwrap();
        for _ in 0..3 {
            std::fs::write(path(&account, uuid::Uuid::new_v4()).unwrap(), b"left behind").unwrap();
        }
        let others = ["login-place-notes.png", "login-place.png", "settings.json"];
        for name in others {
            std::fs::write(folder.join(name), b"not a picture of ours").unwrap();
        }
        let mut places = Cache::default();
        for teleport in 0..4 {
            let pixels = Arc::new(vec![120; 64 * 36 * 4]);
            places.capture(account.clone(), format!("Synthetic region {teleport}"), 64, 36, pixels);
        }
        let catalogue = crate::login_accounts::catalogue_path();
        assert!(crate::saves::wait_for(&catalogue, std::time::Duration::from_secs(30)));
        let current = crate::login_accounts::load()
            .into_iter()
            .find(|current| current.key() == account.key())
            .and_then(|current| current.last_place)
            .expect("last place");
        assert_eq!(current.region, "Synthetic region 3");
        assert_eq!(saved(&folder), [current.image]);
        assert!(others.iter().all(|name| folder.join(name).exists()));
        // and one picture waits for the login screen, not one per teleport
        assert_eq!(places.pending.len(), 1);
        assert_eq!(places.pending[0].1.try_recv().expect("picture").place, current);
        crate::login_accounts::remove(&mut Vec::new(), &account);
        assert!(crate::saves::wait_for(&catalogue, std::time::Duration::from_secs(30)));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Two saved logins of one resident share the folder: each keeps its own.
    #[test]
    fn a_picture_another_login_shows_is_kept() {
        let folder = std::env::temp_dir().join(format!("aurora-places-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let accounts = ["synthetic-alpha", "synthetic-alpha resident"].map(|name| {
            let mut account = Account::from_settings(&crate::settings::Settings::default(), false, None);
            account.username = name.into();
            account.last_place = Some(LastPlace {
                region: String::new(),
                image: uuid::Uuid::new_v4(),
            });
            account
        });
        let mut shown = accounts.clone().map(|account| account.last_place.unwrap().image);
        for image in shown.into_iter().chain([uuid::Uuid::new_v4()]) {
            std::fs::write(folder.join(format!("login-place-{image}.png")), b"picture").unwrap();
        }
        remove_unused(&folder, &accounts);
        let mut left = saved(&folder);
        left.sort();
        shown.sort();
        assert_eq!(left, shown);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
