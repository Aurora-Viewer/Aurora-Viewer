//! A photo, a 360° picture or a film whose transparent surfaces come in the
//! Standard order though the setting asks for the exact one, which the video
//! memory has no room for (`RenderStats::blend_exact_refused`, #7166): it is
//! said once, for the picture lasts longer than the lack of room. The order
//! is the one it began in to its end (`blend_order::set_exact_refused`), but
//! for a live recording, whose frames are the window's: said at the first of
//! them in that order.

use super::*;
use crate::world::notifications::{Data, Kind, Notifications};

/// What a frame drew of a photo or a film.
#[derive(Debug, Default, Clone, Copy)]
struct Drew {
    /// Transparent surfaces in the Standard order for want of memory.
    standard: bool,
    /// A photo or a 360° picture is under way; this frame drew a part of it.
    taking: bool,
    part: bool,
    /// A film is under way; this frame is one of its own.
    filming: bool,
    film_frame: bool,
    /// An outfit batch is under way.
    batch: bool,
}

/// Which pictures were drawn in the Standard order, see the module.
#[derive(Debug, Default)]
pub(super) struct PictureOrder {
    /// A part of the picture under way was.
    picture: bool,
    /// That picture: the numbers of the photo and the 360° picture begun
    /// last.
    begun: (u64, u64),
    /// Said for the film, and for the outfit batch, under way.
    film_said: bool,
    batch_said: bool,
    /// The card that says what the film under way lacks.
    film_card: Option<u64>,
}

impl PictureOrder {
    /// [`Self::frame`], with the picture under way (`begun`): what one given
    /// up or replaced since held is not the next one's, nor is a part still
    /// drawn for it (`asked`: this picture asked for the part).
    fn frame_of(&mut self, begun: (u64, u64), asked: bool, drew: Drew) -> bool {
        if std::mem::replace(&mut self.begun, begun) != begun {
            self.picture = false;
        }
        self.frame(Drew {
            part: drew.part && asked,
            ..drew
        })
    }

    /// Once per frame, after it was drawn; true when the film under way is to
    /// be said.
    fn frame(&mut self, drew: Drew) -> bool {
        self.picture = drew.taking && (self.picture || (drew.part && drew.standard));
        self.batch_said &= drew.batch;
        let say = drew.filming && drew.film_frame && drew.standard && !self.film_said;
        self.film_said = drew.filming && (self.film_said || say);
        self.film_card = self.film_card.filter(|_| drew.filming);
        say
    }

    /// An outfit batch starts: it is said for it too, though the window of the
    /// one before was never closed (`Drew::batch` stays true then).
    pub(super) fn batch_begun(&mut self) {
        self.batch_said = false;
    }

    /// The picture is complete; true when it is to be said: each one, the
    /// first alone of an outfit batch (`batch`), never a preview (`quiet`).
    fn picture(&mut self, quiet: bool, batch: bool) -> bool {
        let say = std::mem::take(&mut self.picture) && !quiet && !(batch && self.batch_said);
        self.batch_said |= say && batch;
        say
    }
}

/// What a photo, a 360° picture or a film goes without for want of memory.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Lacks {
    /// Its transparent surfaces are in the Standard order.
    pub(super) exact_order: bool,
    pub(super) ray_tracing: bool,
}

impl Lacks {
    /// The one text that names all of it; none when nothing lacks.
    fn text(self, film: bool) -> Option<&'static str> {
        Some(match (self.ray_tracing, self.exact_order, film) {
            (false, false, _) => return None,
            (true, false, false) => aurora_i18n::tr!("ray-tracing-aside-photo"),
            (true, false, true) => aurora_i18n::tr!("ray-tracing-aside-film"),
            (false, true, false) => aurora_i18n::tr!("picture-order-photo"),
            (false, true, true) => aurora_i18n::tr!("picture-order-film"),
            (true, true, false) => aurora_i18n::tr!("picture-order-without-ray-tracing-photo"),
            (true, true, true) => aurora_i18n::tr!("picture-order-without-ray-tracing-film"),
        })
    }

    /// The one line of the viewfinder, or the one card: what is said now,
    /// with what was `said` of the same film, whose text it takes the place of.
    fn line(self, said: Self, film: bool) -> Option<&'static str> {
        self.text(film)?;
        Self {
            exact_order: self.exact_order || said.exact_order,
            ray_tracing: self.ray_tracing || said.ray_tracing,
        }
        .text(film)
    }

    /// The title of a card: "Video memory is full" as soon as ray tracing is
    /// not all that lacks.
    fn title(self, said: Self) -> &'static str {
        if self.exact_order || said.exact_order {
            aurora_i18n::tr!("picture-order-title")
        } else {
            aurora_i18n::tr!("ray-tracing-aside-title")
        }
    }

    /// `line` as a card, in the place of the film's one `before`. Returns its
    /// number.
    fn card(self, said: Self, line: &str, before: Option<u64>, notices: &mut Notifications) -> u64 {
        let id = notices.push(Kind::Alert, self.title(said), line, Data::None);
        notices.list.retain(|n| Some(n.id) != before);
        id
    }

    /// `line`, said in the viewfinder, on the film's card `card` too if it is
    /// still listed: the line goes, the card stays. As it is, with no new one
    /// to come up in the viewfinder's view.
    fn on_card(self, said: Self, line: &str, card: Option<u64>, notices: &mut Notifications) {
        if let Some(id) = card {
            notices.relabel(id, Some(self.title(said).to_owned()), Some(line.to_owned()), Vec::new());
        }
    }
}

impl App {
    /// Every frame, after the render and before its pictures are read:
    /// `standard`, its lists held transparent surfaces the exact order was
    /// refused for; `part` and `film_frame`, a picture's part or a film's
    /// frame was asked of it.
    pub(super) fn picture_order_frame(&mut self, standard: bool, part: bool, film_frame: bool) {
        let drew = Drew {
            standard,
            taking: self.snapshots.drawing() || self.capture_360.capturing(),
            part,
            filming: self.director_filming(),
            film_frame,
            batch: self.outfit_batch.is_some(),
        };
        let begun = (self.snapshots.begun(), self.capture_360.begun());
        let asked = self.snapshots.part_asked() || self.capture_360.capturing();
        if self.picture_order.frame_of(begun, asked, drew) {
            self.say_film_lacks(Lacks {
                exact_order: true,
                ..Default::default()
            });
        }
    }

    /// A photo is drawn or a 360° picture is made (`quiet`: a preview,
    /// `batch`: an outfit batch's picture): what it lacks is said.
    /// `untraced`: that it was drawn without ray tracing is to be said
    /// ([`busy_pause::AsideNotice::picture`]).
    pub(super) fn picture_drawn(&mut self, quiet: bool, batch: bool, untraced: bool) {
        let lacks = Lacks {
            exact_order: self.picture_order.picture(quiet, batch),
            ray_tracing: untraced,
        };
        self.say_lacks(lacks, Lacks::default(), false);
    }

    /// The film under way lacks `lacks`, just found: said, beside what was
    /// said of it before.
    pub(super) fn say_film_lacks(&mut self, lacks: Lacks) {
        let said = Lacks {
            exact_order: self.picture_order.film_said,
            ray_tracing: self.ray_tracing_aside.film_said(),
        };
        self.say_lacks(lacks, said, true);
    }

    /// In the viewfinder on its own line, where a photo that failed is said:
    /// the notices' cards stay out of its view. Elsewhere one card.
    fn say_lacks(&mut self, lacks: Lacks, said: Lacks, film: bool) {
        let Some(line) = lacks.line(said, film) else {
            return;
        };
        if lacks.exact_order {
            log::info!("blend order: a photo or a film in the Standard order, for want of video memory");
        }
        if lacks.ray_tracing {
            log::info!("ray tracing: a photo or a film without it, for want of video memory");
        }
        let before = self.picture_order.film_card.filter(|_| film);
        if self.viewfinder_on() {
            let now = self.egui_ctx.input(|i| i.time);
            self.snapshots.vf.say_lacking(line, now, 5.0);
            lacks.on_card(said, line, before, &mut self.world.notifications);
            return;
        }
        let id = lacks.card(said, line, before, &mut self.world.notifications);
        if film {
            self.picture_order.film_card = Some(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PART: Drew = Drew {
        standard: true,
        taking: true,
        part: true,
        filming: false,
        film_frame: false,
        batch: false,
    };
    const FILM: Drew = Drew {
        standard: true,
        taking: false,
        part: false,
        filming: true,
        film_frame: true,
        batch: false,
    };

    #[test]
    fn a_photo_in_the_standard_order_is_said_once() {
        let mut o = PictureOrder::default();
        assert!(!o.frame(PART));
        assert!(o.picture(false, false));
        assert!(!o.picture(false, false), "once");
        // one part of several shows transparent surfaces: enough
        o.frame(Drew { standard: false, ..PART });
        o.frame(PART);
        o.frame(Drew { standard: false, ..PART });
        assert!(o.picture(false, false));
        // the next photo is said too
        o.frame(PART);
        assert!(o.picture(false, false));
    }

    #[test]
    fn a_photo_in_the_exact_order_says_nothing() {
        let mut o = PictureOrder::default();
        o.frame(Drew { standard: false, ..PART });
        assert!(!o.picture(false, false));
        // the window's own frames, before it and while it waits
        o.frame(Drew {
            taking: false,
            part: false,
            ..PART
        });
        o.frame(Drew { part: false, ..PART });
        assert!(!o.picture(false, false));
        // a photo given up leaves nothing to the next one
        o.frame(PART);
        o.frame(Drew {
            standard: false,
            taking: false,
            part: false,
            ..PART
        });
        o.frame(Drew { standard: false, ..PART });
        assert!(!o.picture(false, false));
    }

    /// #7166: a photo begun before the next frame's report took over what the
    /// one given up, or the preview it replaced, had held.
    #[test]
    fn a_photo_begun_at_once_does_not_answer_for_the_one_before() {
        let clear = Drew { standard: false, ..PART };
        let mut o = PictureOrder::default();
        // a photo given up, the next one begun before the next frame
        o.frame_of((1, 0), true, PART);
        o.frame_of((2, 0), true, clear);
        assert!(!o.picture(false, false));
        // replaced in the middle of a frame that still draws its part
        o.frame_of((3, 0), true, PART);
        o.frame_of((4, 0), false, PART);
        o.frame_of((4, 0), true, clear);
        assert!(!o.picture(false, false));
        // nor a 360° picture for a photo
        o.frame_of((4, 1), true, PART);
        o.frame_of((5, 1), true, clear);
        assert!(!o.picture(false, false));
        // the parts of one picture count together
        o.frame_of((6, 1), true, PART);
        o.frame_of((6, 1), true, clear);
        assert!(o.picture(false, false));
    }

    #[test]
    fn previews_say_nothing_and_an_outfit_batch_once() {
        let mut o = PictureOrder::default();
        o.frame(PART);
        assert!(!o.picture(true, false), "a preview");
        assert!(!o.picture(false, false), "nor the photo after it");
        let batch = Drew { batch: true, ..PART };
        o.frame(batch);
        assert!(o.picture(false, true));
        o.frame(batch);
        assert!(!o.picture(false, true));
        // a photo taken meanwhile, then the next batch
        o.frame(batch);
        assert!(o.picture(false, false));
        o.frame(Drew {
            taking: false,
            batch: false,
            ..PART
        });
        o.frame(batch);
        assert!(o.picture(false, true));
    }

    /// #7166: a batch started from the window of the one before said nothing.
    #[test]
    fn the_next_outfit_batch_is_said_too_with_its_window_still_open() {
        let batch = Drew { batch: true, ..PART };
        let mut o = PictureOrder::default();
        for _ in 0..2 {
            o.batch_begun();
            o.frame(batch);
            assert!(o.picture(false, true));
            o.frame(batch);
            assert!(!o.picture(false, true), "once a batch");
            // finished, its window open
            o.frame(Drew {
                taking: false,
                part: false,
                ..batch
            });
        }
    }

    /// #7166: a 360° picture is said once its panorama is made, frames after
    /// its last face; one that could not be made says nothing.
    #[test]
    fn a_360_picture_keeps_its_order_until_its_panorama_is_made() {
        let waits = Drew {
            standard: false,
            part: false,
            ..PART
        };
        let mut o = PictureOrder::default();
        o.frame_of((0, 1), true, PART);
        o.frame_of((0, 1), true, waits);
        o.frame_of((0, 1), true, waits);
        assert!(o.picture(false, false));
        // given up while it waits
        o.frame_of((0, 2), true, PART);
        o.frame_of((0, 2), true, waits);
        o.frame_of((0, 2), false, Drew { taking: false, ..waits });
        assert!(!o.picture(false, false));
    }

    /// #7166: the viewfinder has one line, and the second text took the first
    /// one's place: a photo that lacked both named ray tracing alone.
    #[test]
    fn the_viewfinder_names_both_things_a_picture_lacks() {
        let order = Lacks {
            exact_order: true,
            ray_tracing: false,
        };
        let tracing = Lacks {
            exact_order: false,
            ray_tracing: true,
        };
        let both = Lacks {
            exact_order: true,
            ray_tracing: true,
        };
        let none = Lacks::default();
        for (film, alone, joined) in [
            (
                false,
                [aurora_i18n::tr!("picture-order-photo"), aurora_i18n::tr!("ray-tracing-aside-photo")],
                aurora_i18n::tr!("picture-order-without-ray-tracing-photo"),
            ),
            (
                true,
                [aurora_i18n::tr!("picture-order-film"), aurora_i18n::tr!("ray-tracing-aside-film")],
                aurora_i18n::tr!("picture-order-without-ray-tracing-film"),
            ),
        ] {
            assert_eq!(none.line(none, film), None);
            assert_eq!(none.line(both, film), None, "said already");
            assert_eq!(order.line(none, film), Some(alone[0]));
            assert_eq!(tracing.line(none, film), Some(alone[1]));
            assert_eq!(both.line(none, film), Some(joined));
            // found one after the other, in a film
            assert_eq!(order.line(tracing, film), Some(joined));
            assert_eq!(tracing.line(order, film), Some(joined));
        }
        // the text itself names both
        for (language, words) in [
            ("en", ["without ray tracing", "Standard order"]),
            ("fr", ["sans lancer de rayons", "ordre Standard"]),
            ("ja", ["レイトレーシングなし", "「標準」"]),
        ] {
            for text in [
                aurora_i18n::text_in(language, "picture-order-without-ray-tracing-photo"),
                aurora_i18n::text_in(language, "picture-order-without-ray-tracing-film"),
            ] {
                assert!(words.iter().all(|word| text.contains(word)), "{language}: {text}");
            }
        }
    }

    /// #7166: after a refusal at the start a photo lacks both, and two cards
    /// said nearly the same. Each alone has its own card.
    #[test]
    fn one_card_says_all_that_a_picture_lacks() {
        let none = Lacks::default();
        let order = Lacks { exact_order: true, ..none };
        let tracing = Lacks { ray_tracing: true, ..none };
        let both = Lacks {
            exact_order: true,
            ray_tracing: true,
        };
        let full = aurora_i18n::tr!("picture-order-title");
        let paused = aurora_i18n::tr!("ray-tracing-aside-title");
        let cards = |n: &Notifications| n.list.iter().map(|n| (n.title.clone(), n.body.clone())).collect::<Vec<_>>();
        for (lacks, title, body) in [
            (order, full, aurora_i18n::tr!("picture-order-photo")),
            (tracing, paused, aurora_i18n::tr!("ray-tracing-aside-photo")),
            (both, full, aurora_i18n::tr!("picture-order-without-ray-tracing-photo")),
        ] {
            let mut notices = Notifications::default();
            let line = lacks.line(none, false).expect("said");
            lacks.card(none, line, None, &mut notices);
            assert_eq!(cards(&notices), [(title.to_owned(), body.to_owned())]);
            // the next photo has its own
            lacks.card(none, line, None, &mut notices);
            assert_eq!(notices.list.len(), 2);
        }
        // a film whose second lack is found later: one card for the film, and
        // another notice stays
        for (first, second, title) in [(order, tracing, full), (tracing, order, paused)] {
            let mut notices = Notifications::default();
            notices.push(Kind::Info, "Another", "notice", Data::None);
            let line = first.line(none, true).expect("said");
            let before = first.card(none, line, None, &mut notices);
            assert_eq!(cards(&notices)[1], (title.to_owned(), line.to_owned()));
            let line = second.line(first, true).expect("said");
            second.card(first, line, Some(before), &mut notices);
            let joined = aurora_i18n::tr!("picture-order-without-ray-tracing-film");
            assert_eq!(cards(&notices)[1..], [(full.to_owned(), joined.to_owned())]);
            assert_eq!(notices.list[0].title, "Another");
        }
    }

    /// A film's card said the one lack found before the viewfinder opened,
    /// and went on saying it alone once the other was found there.
    #[test]
    fn the_films_card_follows_what_the_viewfinder_says() {
        let none = Lacks::default();
        let order = Lacks { exact_order: true, ..none };
        let tracing = Lacks { ray_tracing: true, ..none };
        let full = aurora_i18n::tr!("picture-order-title");
        let joined = aurora_i18n::tr!("picture-order-without-ray-tracing-film");
        for (first, second) in [(order, tracing), (tracing, order)] {
            let mut notices = Notifications::default();
            let card = first.card(none, first.line(none, true).expect("said"), None, &mut notices);
            notices.push(Kind::Info, "Another", "notice", Data::None);
            assert!(notices.take_departures().is_empty());
            let line = second.line(first, true).expect("said");
            second.on_card(first, line, Some(card), &mut notices);
            let listed: Vec<_> = notices.list.iter().map(|n| (n.id, n.title.as_str(), n.body.as_str())).collect();
            assert_eq!(listed.len(), 2, "no new card");
            assert_eq!(listed[0], (card, full, joined));
            assert_eq!(listed[1].1, "Another");
            // the history keeps the same text
            notices.list.retain(|n| n.id != card);
            let gone = notices.take_departures();
            assert_eq!((gone[0].title.as_str(), gone[0].body.as_str()), (full, joined));
            // closed by the user, or none: no card comes
            second.on_card(first, line, Some(card), &mut notices);
            second.on_card(first, line, None, &mut notices);
            assert_eq!(notices.list.len(), 1);
        }
    }

    /// The card of a film is not taken away by the next film's.
    #[test]
    fn the_next_film_has_a_card_of_its_own() {
        let mut o = PictureOrder::default();
        assert!(o.frame(FILM));
        o.film_card = Some(7);
        o.frame(FILM);
        assert_eq!(o.film_card, Some(7));
        o.frame(Drew { filming: false, ..FILM });
        assert_eq!(o.film_card, None);
    }

    #[test]
    fn a_film_is_said_at_its_first_frame_in_the_standard_order() {
        let mut o = PictureOrder::default();
        assert!(!o.frame(Drew { standard: false, ..FILM }));
        assert!(!o.frame(Drew { film_frame: false, ..FILM }), "the window's frame");
        assert!(o.frame(FILM));
        assert!(!o.frame(FILM), "once");
        // back in the exact order, then not again: the same film
        assert!(!o.frame(Drew { standard: false, ..FILM }));
        assert!(!o.frame(FILM));
        // the next film
        assert!(!o.frame(Drew {
            filming: false,
            film_frame: false,
            ..FILM
        }));
        assert!(o.frame(FILM));
    }
}
