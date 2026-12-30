// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] media_plugins/libvlc/media_plugin_libvlc.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Video and sound played by the built-in browser: a page of Aurora's own
//! that holds one `<video>`, instead of a video plugin beside the browser.
//!
//! The browser is kept up to date with the pages, and it loads a media the
//! way it loads any other: from the web only. The page is a `data:` address
//! the viewer writes itself. It holds the address of the media,
//! percent-encoded, so nothing of that address can become markup or script,
//! and it never leads to another page.
//!
//! The media plugin protocol has no transport for the browser, so:
//! - orders (pause, seek...) are scripts run in the page, by
//!   `execute_javascript`; on macOS the volume too, which the plugin there
//!   leaves alone ([`Player::set_volume`]);
//! - the page tells its state in its title, the one text of a page the
//!   plugin sends to the viewer ([`Player::report`]).
//!
//! A Shoutcast radio at the bare address of its server has a second address
//! for a browser ([`station`]).
//!
//! The picture fills the whole surface, as LibVLC's does (the
//! `libvlc_video_set_format` of `playMedia`,
//! indra/media_plugins/libvlc/media_plugin_libvlc.cpp).

use crate::media::MediaStatus;
use std::fmt::Write;

/// The page, around the start values and the address of the media.
/// `document.title` is `<page number>|<state>|<position>|<length>`: the
/// number tells the reports of this page from those of the one before.
/// `next` is the address to try when the first fails; another source starts
/// from the player's defaults, so what was asked last (`asked`) is asked
/// again.
const HEAD: &str = "<!doctype html><meta charset=utf-8><meta name=referrer content=no-referrer>\
<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}\
video{display:block;width:100%;height:100%;object-fit:fill}</style><video></video><script>\
const v=document.querySelector('video');let last='',next='',asked;\
const say=()=>{const s=[page,v.error&&!next?'error':v.ended?'done':v.paused?'paused':v.readyState<3?'loading':'playing',\
v.currentTime.toFixed(1),v.duration].join('|');if(s!==last)document.title=last=s};\
const set=(paused,loop,rate,time)=>{asked=[paused,loop,rate,-1];v.loop=loop;v.playbackRate=rate;if(time>=0)v.currentTime=time;\
if(paused)v.pause();else v.play().catch(()=>{})};\
v.addEventListener('error',()=>{if(next){v.src=next;next='';set(...asked)}});";

const TAIL: &str = "for(const e of['playing','pause','ended','error','seeked','waiting','loadedmetadata','durationchange'])\
v.addEventListener(e,say);setInterval(say,500);say();</script>";

/// One media in the browser: what was asked of it, and its page.
#[derive(Debug)]
pub(crate) struct Player {
    /// The address of the media, as the viewer asked for it.
    url: String,
    /// The number of the page loaded last.
    page: u32,
    /// The page answered: it takes orders.
    ready: bool,
    paused: bool,
    looping: bool,
    rate: f64,
    /// A position asked for before the page could take it.
    seek: Option<f64>,
    /// The volume the page gives its media; `None` where the plugin or the
    /// viewer sets the sound of the whole browser.
    volume: Option<f32>,
}

impl Player {
    /// `own_volume`: the page sets the volume of its media, silent until it
    /// is given one.
    pub fn new(own_volume: bool) -> Self {
        Player {
            url: String::new(),
            page: 0,
            ready: false,
            paused: false,
            looping: false,
            rate: 1.0,
            seek: None,
            volume: own_volume.then_some(0.0),
        }
    }
}

/// What the page says of its media.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Report {
    pub status: MediaStatus,
    pub time: f64,
    /// 0 when the media has no known end (a radio).
    pub duration: f64,
}

impl Player {
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The page that plays `url`, from its start and with what was asked so
    /// far.
    pub fn load(&mut self, url: &str) -> String {
        self.url = url.trim().to_owned();
        self.page = self.page.wrapping_add(1);
        self.ready = false;
        self.seek = None;
        let mut page = HEAD.to_owned();
        // `page` is read by `say`, which only runs once it is set
        let _ = write!(page, "const page={};v.src=decodeURIComponent('", self.page);
        let media = absolute(&self.url);
        escape(&media, &mut page);
        page.push_str("');");
        if let Some(station) = station(&media) {
            page.push_str("next=decodeURIComponent('");
            escape(&station, &mut page);
            page.push_str("');");
        }
        page.push_str(&self.order());
        page.push_str(TAIL);
        let mut address = String::from("data:text/html;charset=utf-8,");
        escape(&page, &mut address);
        address
    }

    /// The script that gives the page what is asked now.
    fn order(&self) -> String {
        format!(
            "{}set({},{},{},{});",
            self.volume_order().unwrap_or_default(),
            self.paused,
            self.looping,
            finite(self.rate, 1.0),
            self.seek.map_or(-1.0, |t| finite(t, 0.0).max(0.0))
        )
    }

    /// The volume's own part of `order`.
    fn volume_order(&self) -> Option<String> {
        let volume = self.volume?;
        let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
        Some(format!("v.volume={volume};"))
    }

    /// `order` once the page takes it; before, the page's first report asks
    /// for it.
    fn say(&mut self) -> Option<String> {
        self.ready.then(|| {
            let order = self.order();
            self.seek = None;
            order
        })
    }

    pub fn start(&mut self, rate: f64) -> Option<String> {
        self.paused = false;
        self.rate = rate;
        self.say()
    }

    pub fn pause(&mut self) -> Option<String> {
        self.paused = true;
        self.say()
    }

    /// Paused at the start.
    pub fn stop(&mut self) -> Option<String> {
        self.paused = true;
        self.seek = Some(0.0);
        self.say()
    }

    pub fn seek(&mut self, time: f64) -> Option<String> {
        self.seek = Some(time);
        self.say()
    }

    pub fn set_loop(&mut self, looping: bool) -> Option<String> {
        self.looping = looping;
        self.say()
    }

    /// The volume alone, where the page sets it: it changes with every step
    /// of the avatar, and the whole order would play an ended media again.
    pub fn set_volume(&mut self, volume: f32) -> Option<String> {
        *self.volume.as_mut()? = volume;
        self.volume_order().filter(|_| self.ready)
    }

    /// A title of the page: what it says of the media, and the script to run
    /// when what was asked changed while it loaded. `None` for the title of
    /// an earlier page, or for Chromium's own (a page without one yet shows
    /// its address).
    pub fn report(&mut self, title: &str) -> Option<(Report, Option<String>)> {
        let mut parts = title.split('|');
        let page: u32 = parts.next()?.parse().ok()?;
        let status = match parts.next()? {
            "loading" => MediaStatus::Loading,
            "playing" => MediaStatus::Playing,
            "paused" => MediaStatus::Paused,
            "done" => MediaStatus::Done,
            "error" => MediaStatus::Error,
            _ => return None,
        };
        let time: f64 = parts.next()?.parse().ok()?;
        // "NaN" before it is known, "Infinity" for a live stream
        let duration: f64 = parts.next()?.parse().ok()?;
        if page != self.page || parts.next().is_some() {
            return None;
        }
        let first = !std::mem::replace(&mut self.ready, true);
        Some((
            Report {
                status,
                time: finite(time, 0.0),
                duration: finite(duration, 0.0),
            },
            first.then(|| self.say()).flatten(),
        ))
    }
}

fn finite(value: f64, otherwise: f64) -> f64 {
    if value.is_finite() { value } else { otherwise }
}

/// The address with its scheme: from a `data:` page one without would name
/// nothing.
fn absolute(url: &str) -> String {
    let has_scheme = url
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"));
    if has_scheme { url.to_owned() } else { format!("http://{url}") }
}

/// The second address of a media whose address names a server and nothing on
/// it, as the radios of the world often do (`http://radio.example:8000`): a
/// Shoutcast 2 server sends its sound there to LibVLC, but its own web page
/// to whatever calls itself a browser, and the sound to all at `/;`. `None`
/// for any other address.
fn station(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let server = rest.strip_suffix('/').unwrap_or(rest);
    (!server.is_empty() && !server.contains(['/', '?', '#', '\\'])).then(|| format!("{scheme}://{server}/;"))
}

/// Every byte but letters, digits and `-_.` as `%XX`: read back by
/// `decodeURIComponent`, or by the browser in a `data:` address, and nothing
/// that ends a string, a tag or an address.
fn escape(text: &str, out: &mut String) {
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unescape(text: &str) -> String {
        let mut bytes = Vec::new();
        let mut rest = text.as_bytes();
        while let Some((&b, tail)) = rest.split_first() {
            if b == b'%' {
                bytes.push(u8::from_str_radix(std::str::from_utf8(&tail[..2]).unwrap(), 16).unwrap());
                rest = &tail[2..];
            } else {
                bytes.push(b);
                rest = tail;
            }
        }
        String::from_utf8(bytes).unwrap()
    }

    /// The page behind the `data:` address, and the address its player reads.
    fn opened(address: &str) -> (String, String) {
        let page = unescape(address.strip_prefix("data:text/html;charset=utf-8,").expect("a page of our own"));
        let start = page.find("decodeURIComponent('").expect("the media") + "decodeURIComponent('".len();
        let end = start + page[start..].find('\'').expect("its end");
        let media = unescape(&page[start..end]);
        (page, media)
    }

    #[test]
    fn the_address_of_a_media_is_never_markup_nor_script() {
        for url in [
            "http://a.example/film.mp4?x=1&y=%20#t=3",
            "https://a.example/'</script><script>alert(1)</script>",
            "https://a.example/\\');alert(1);//",
            "https://a.example/été/東京.webm",
        ] {
            let address = Player::new(false).load(url);
            assert!(!address.contains(['#', '<', '\'', '"', ' ', '\\']), "{address}");
            let (page, media) = opened(&address);
            assert_eq!(media, url);
            assert_eq!(page.matches("<script>").count(), 1, "{url}");
            assert_eq!(page.matches("</script>").count(), 1, "{url}");
            assert!(!page.contains("alert(1)"), "{url}");
        }
    }

    #[test]
    fn an_address_without_a_scheme_is_a_web_one() {
        let media = |url: &str| opened(&Player::new(false).load(url)).1;
        assert_eq!(media("a.example/film.mp4"), "http://a.example/film.mp4");
        assert_eq!(media("a.example:8000/live"), "http://a.example:8000/live");
        assert_eq!(media(" HTTPS://a.example/x "), "HTTPS://a.example/x");
        // whatever got here, the page only asks the web
        assert_eq!(media("file://computer/share/x.mp4"), "http://file://computer/share/x.mp4");
        assert_eq!(media("//computer/share/x.mp4"), "http:////computer/share/x.mp4");
    }

    #[test]
    fn a_station_at_the_bare_address_of_its_server_has_a_second_one() {
        for (url, second) in [
            ("http://radio.example:8000", "http://radio.example:8000/;"),
            ("http://radio.example:8000/", "http://radio.example:8000/;"),
            ("HTTPS://radio.example", "HTTPS://radio.example/;"),
            ("http://[2001:db8::1]:8000", "http://[2001:db8::1]:8000/;"),
        ] {
            assert_eq!(station(url).as_deref(), Some(second), "{url}");
        }
        for url in [
            "http://radio.example:8000/stream",
            "http://radio.example:8000/;",
            "http://radio.example:8000/;stream.mp3",
            "http://radio.example:8000/?sid=2",
            "http://radio.example:8000#1",
            "http://radio.example:8000//",
            "http://",
            "",
        ] {
            assert_eq!(station(url), None, "{url}");
        }
        // the page is told of it, and only then
        let (page, media) = opened(&Player::new(false).load("radio.example:8000"));
        assert_eq!(media, "http://radio.example:8000");
        assert!(
            page.contains("next=decodeURIComponent('http%3A%2F%2Fradio.example%3A8000%2F%3B');"),
            "{page}"
        );
        let (page, _) = opened(&Player::new(false).load("http://radio.example:8000/stream"));
        assert!(!page.contains("next=decodeURIComponent("), "{page}");
    }

    #[test]
    fn the_page_says_its_state_in_its_title() {
        let mut p = Player::new(false);
        p.load("http://a.example/film.mp4");
        let (report, _) = p.report("1|playing|12.5|25.066").expect("a report");
        assert_eq!(
            report,
            Report {
                status: MediaStatus::Playing,
                time: 12.5,
                duration: 25.066
            }
        );
        // a length not known yet, a radio
        assert_eq!(p.report("1|loading|0.0|NaN").unwrap().0.duration, 0.0);
        assert_eq!(p.report("1|playing|3.0|Infinity").unwrap().0.duration, 0.0);
        for (word, status) in [
            ("paused", MediaStatus::Paused),
            ("done", MediaStatus::Done),
            ("error", MediaStatus::Error),
        ] {
            assert_eq!(p.report(&format!("1|{word}|0|1")).unwrap().0.status, status);
        }
        // titles that are no report of this page
        for title in [
            "",
            "data:text/html;charset=utf-8,x",
            "0|playing|1|2",
            "2|playing|1|2",
            "1|playing|1",
            "1|playing|1|2|3",
            "1|other|1|2",
        ] {
            assert!(p.report(title).is_none(), "{title:?}");
        }
    }

    #[test]
    fn orders_given_while_the_page_loads_wait_for_it() {
        let mut p = Player::new(false);
        assert_eq!(p.set_loop(true), None);
        let (page, _) = opened(&p.load("http://a.example/film.mp4"));
        assert!(page.contains("set(false,true,1,-1);"), "{page}");
        // paused and moved before the page answers: told at its first report
        assert_eq!(p.pause(), None);
        assert_eq!(p.seek(7.5), None);
        let (_, order) = p.report("1|loading|0.0|NaN").unwrap();
        assert_eq!(order.as_deref(), Some("set(true,true,1,7.5);"));
        // then at once, a position only once
        assert_eq!(p.report("1|paused|7.5|20").unwrap().1, None);
        assert_eq!(p.start(1.0).as_deref(), Some("set(false,true,1,-1);"));
        assert_eq!(p.stop().as_deref(), Some("set(true,true,1,0);"));
        assert_eq!(p.seek(f64::NAN).as_deref(), Some("set(true,true,1,0);"));
        // another media: its page takes no order before it answers, and the
        // last report of the page before is not one
        p.start(1.0);
        p.load("http://a.example/other.mp4");
        assert!(p.report("1|playing|9.0|20").is_none());
        assert_eq!(p.pause(), None);
        assert_eq!(p.report("2|loading|0.0|NaN").unwrap().1.as_deref(), Some("set(true,true,1,-1);"));
    }

    #[test]
    fn a_page_that_sets_its_own_volume_starts_silent_and_keeps_the_last_one() {
        let mut p = Player::new(true);
        let (page, _) = opened(&p.load("http://a.example/film.mp4"));
        assert!(page.contains("v.volume=0;set(false,false,1,-1);"), "{page}");
        // asked for before the page answers: told at its first report
        assert_eq!(p.set_volume(0.25), None);
        let (_, order) = p.report("1|loading|0.0|NaN").unwrap();
        assert_eq!(order.as_deref(), Some("v.volume=0.25;set(false,false,1,-1);"));
        // then at once and alone: `set` would play an ended media again
        assert_eq!(p.set_volume(0.5).as_deref(), Some("v.volume=0.5;"));
        // a script that throws would lose the orders after it
        assert_eq!(p.set_volume(3.0).as_deref(), Some("v.volume=1;"));
        assert_eq!(p.set_volume(-1.0).as_deref(), Some("v.volume=0;"));
        assert_eq!(p.set_volume(f32::NAN).as_deref(), Some("v.volume=0;"));
        // the next media starts at the volume of this one
        p.set_volume(0.5);
        let (page, _) = opened(&p.load("http://a.example/other.mp4"));
        assert!(page.contains("v.volume=0.5;set("), "{page}");
    }

    #[test]
    fn elsewhere_the_page_leaves_the_volume_alone() {
        let mut p = Player::new(false);
        let (page, _) = opened(&p.load("http://a.example/film.mp4"));
        assert!(!page.contains("volume"), "{page}");
        p.report("1|playing|0.0|20").unwrap();
        assert_eq!(p.set_volume(0.5), None);
        assert_eq!(p.pause().as_deref(), Some("set(true,false,1,-1);"));
    }
}
