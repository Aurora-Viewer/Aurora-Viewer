//! The whole of the streamer, thrown about by dice: a network that answers in
//! pieces, late, with the whole file or with an error, a disk that falls silent
//! and answers again, a card whose pages are slow to come and whose memory runs
//! out, places left and come back to, textures refreshed, evicted, lowered, read
//! as a color and then as another map, a new card. After each step what it
//! counts and lists is what its entries say, every picture that the card was
//! given is, to the last bit, the one that its file gives, and what stands in
//! for the others is that of their map. Once all is calm nothing is left undone,
//! a second visit asks the network for nothing, and a third one does without the
//! disk.
//!
//! The workers are real threads: a seed plays the same events again, not the
//! same race. A failure tells the last ones.

use super::tests::{RefreshBench, entry, walked};
use super::travel::Room;
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

const ONLINE: Option<&str> = Some("https://offline.invalid/");
const PLACES: [aurora_net::RegionHandle; 3] = [256_000 << 32 | 256_000, 256_256 << 32 | 256_000, 300_032 << 32 | 256_000];

/// splitmix64.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n as u64) as usize
    }

    fn once_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn one_of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nature {
    Sound,
    /// The same, that the appearance service serves.
    Bake,
    /// The server has a file that is cut short, damaged, or no texture.
    Broken,
    Missing,
}

/// A texture of the server: the file of each of its versions, a refresh being
/// what brings the next one. (A real one never changes. Here nothing of the
/// version before may come back.)
struct Made {
    id: Uuid,
    nature: Nature,
    files: Vec<Vec<u8>>,
}

impl Made {
    fn sound(&self) -> bool {
        matches!(self.nature, Nature::Sound | Nature::Bake)
    }
}

const VERSIONS: usize = 4;
/// The sculpt map of the world.
const SHAPE: usize = 3;

static WORLD: LazyLock<Vec<Made>> = LazyLock::new(|| {
    use Nature::*;
    // (sides, components, how its alpha goes, lossless, what it is)
    let all = [
        (8, 8, 3, 0, true, Sound),
        (16, 64, 4, 1, false, Sound),
        (32, 32, 4, 2, false, Sound),
        (64, 64, 3, 0, true, Sound),
        (128, 128, 3, 0, false, Bake),
        (256, 256, 4, 0, false, Sound),
        (256, 256, 4, 1, false, Sound),
        (512, 512, 3, 0, false, Sound),
        (256, 512, 4, 2, true, Sound),
        (512, 128, 3, 0, false, Sound),
        (1024, 1024, 3, 0, false, Sound),
        (1024, 512, 4, 2, false, Sound),
        // cut short, a byte changed, not a texture
        (256, 256, 3, 0, false, Broken),
        (512, 512, 3, 0, false, Broken),
        (64, 64, 3, 0, false, Broken),
        (64, 64, 3, 0, false, Missing),
    ];
    let mut broken = 0;
    let made = |(n, (w, h, components, alpha, lossless, nature)): (usize, (u32, u32, u8, u32, bool, Nature))| {
        let mut files: Vec<Vec<u8>> = (0..VERSIONS)
            .map(|version| {
                let pixels = pixels((n * VERSIONS + version) as u64, (w, h), components, alpha);
                aurora_assets::j2k::encode_texture_j2k(w, h, components, &pixels, lossless).expect("a texture")
            })
            .collect();
        if nature == Broken {
            for file in &mut files {
                match broken {
                    0 => file.truncate(file.len() * 3 / 5),
                    1 => {
                        let at = file.len() / 3;
                        file[at] ^= 0x15;
                    }
                    _ => file.iter_mut().for_each(|byte| *byte = byte.wrapping_mul(7)),
                }
            }
            broken += 1;
        }
        Made {
            id: Uuid::from_u128(0x5701_0000 + n as u128),
            nature,
            files,
        }
    };
    all.into_iter().enumerate().map(made).collect()
});

/// Something to see at every level, unlike what another seed gives.
fn pixels(seed: u64, (w, h): (u32, u32), components: u8, alpha: u32) -> Vec<u8> {
    let mut dice = Dice(seed);
    let tint: [u32; 3] = std::array::from_fn(|_| dice.below(150) as u32);
    let mut pixels = Vec::with_capacity((w * h * u32::from(components)) as usize);
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        let grain = (i + seed as u32).wrapping_mul(2_654_435_761) >> 27;
        let shape = if (x / 7 + y / 5) % 2 == 0 { 40 } else { 0 };
        pixels.extend(tint.map(|t| (t + grain + shape + 30 * y / h) as u8));
        if components == 4 {
            pixels.push(match alpha {
                0 => 255,
                1 => [0, 255][((x / 4 + y / 4) % 2) as usize],
                _ => (255 * x / w) as u8,
            });
        }
    }
    pixels
}

/// What the card shows of a texture: each level by its size and the print of
/// its texels, and what they say of its alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Look {
    mips: Vec<(u32, u32, u64)>,
    alpha: (AlphaKind, bool),
}

impl Look {
    fn of(mips: &[(u32, u32, Vec<u8>)], alpha: (AlphaKind, bool)) -> Self {
        let print = |(w, h, texels): &(u32, u32, Vec<u8>)| {
            assert_eq!(texels.len(), (w * h * 4) as usize);
            (*w, *h, print(texels))
        };
        Self {
            mips: mips.iter().map(print).collect(),
            alpha,
        }
    }
}

fn print(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// A level of a texture, of a version of it, made from its first bytes.
type Way = (usize, usize, u8, usize);

/// What it is to look like, and the pixels that a shape takes of it. None: they
/// give no picture of that level.
fn made(way: Way) -> Option<(Arc<Look>, u64)> {
    type Known = HashMap<Way, Option<(Arc<Look>, u64)>>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = known().get(&way) {
        return made.clone();
    }
    let (texture, version, level, length) = way;
    let job = DecodeJob {
        id: WORLD[texture].id,
        discard: level,
        from: FINISHED,
        keep_pixels: true,
        bc7: false,
        harmed: false,
        nonblocking_rgba: false,
        cache: None,
    };
    let file = &WORLD[texture].files[version][..length];
    let made = match decoded(job, file, None, &DecodeMeter::default()) {
        JobResult::Texture {
            discard,
            mips,
            alpha,
            alpha_channel,
            sculpt,
            ..
        } if discard == level => Some((
            Arc::new(Look::of(&mips, (alpha, alpha_channel))),
            sculpt.map_or(0, |map| print(&map.pixels)),
        )),
        _ => None,
    };
    known().insert(way, made.clone());
    made
}

#[derive(Clone, Debug)]
struct Sent {
    id: Uuid,
    epoch: u32,
    level: u8,
    from: usize,
    look: Look,
}

impl Sent {
    /// That of its layer.
    fn size(&self) -> ChainSize {
        let (w, h, _) = self.look.mips[0];
        (TexelFormat::Rgba8, w, h, self.look.mips.len() as u32)
    }
}

/// The card: its slots, and the pages of each size, which are not there at once.
#[derive(Default)]
struct Card {
    left: Vec<u32>,
    /// What each slot in use shows. None: what stands in for it.
    slots: HashMap<u32, Option<Sent>>,
    /// That of the texture read as this map, or the missing grey once it will
    /// not come.
    stands: HashMap<u32, (ReadAs, bool)>,
    /// The frames that the page of a size still takes.
    pages: HashMap<ChainSize, u32>,
    /// The frames that a new one takes. With one, it comes between two uploads
    /// of the frame that asks for it.
    slow: u32,
    /// Its memory is full until then.
    full: Option<Instant>,
    /// No layer to lower a texture into.
    crowded: bool,
    refused: u64,
    /// What it was given since this was looked at.
    given: Vec<Sent>,
}

impl Card {
    fn new(slots: u32, slow: u32) -> Self {
        Self {
            left: (100..100 + slots).collect(),
            slow,
            ..Default::default()
        }
    }

    fn frame(&mut self) {
        self.pages.values_mut().for_each(|left| *left = left.saturating_sub(1));
    }

    fn bytes(&self) -> u64 {
        let of = |sent: &Sent| sent.look.mips.iter().map(|(w, h, _)| u64::from(w * h * 4)).sum::<u64>();
        self.slots.values().flatten().map(of).sum()
    }

    /// As `TextureTable::try_shrink`.
    fn shrink(&mut self, slot: u32, levels: u32, waited: Option<u64>) -> ShrinkResult {
        let Some(sent) = self.slots.get_mut(&slot).expect("a slot in use") else {
            return ShrinkResult::Invalid;
        };
        if self.crowded {
            return ShrinkResult::Wait(waited.unwrap_or(1));
        }
        let levels = levels.min(sent.look.mips.len() as u32 - 1);
        if levels == 0 {
            return ShrinkResult::Invalid;
        }
        sent.look.mips.drain(..levels as usize);
        sent.level += levels as u8;
        ShrinkResult::Applied(levels)
    }
}

impl SlotTable for Card {
    fn stand_in(&mut self, read_as: ReadAs) -> Option<u32> {
        let slot = self.left.pop()?;
        assert!(self.slots.insert(slot, None).is_none(), "slot {slot} is in use already");
        self.stands.insert(slot, (read_as, false));
        Some(slot)
    }

    fn show_stand_in(&mut self, slot: u32, read_as: ReadAs) {
        assert!(self.slots.contains_key(&slot), "a slot that nobody has");
        self.stands.insert(slot, (read_as, false));
    }

    fn free(&mut self, slot: u32) {
        assert!(self.slots.remove(&slot).is_some(), "slot {slot} is given back twice");
        self.left.push(slot);
    }

    fn show_loading(&mut self, slot: u32) -> bool {
        self.stands.get_mut(&slot).expect("a slot in use").1 = false;
        self.slots.get_mut(&slot).expect("a slot in use").take().is_some()
    }

    fn show_missing(&mut self, slot: u32) -> bool {
        let loads = self.slots.get(&slot).expect("a slot in use").is_none();
        self.stands.get_mut(&slot).expect("a slot in use").1 |= loads;
        loads
    }

    fn create(&mut self, _: &[MipLevel]) -> Option<u32> {
        unreachable!("the demo's textures alone")
    }

    fn replace(&mut self, _: u32, _: &[MipLevel]) -> bool {
        unreachable!("the local textures alone")
    }

    fn refused_for_memory(&self) -> bool {
        false
    }
}

impl PagedTable for Card {
    fn expect_pages(&mut self, chains: impl Iterator<Item = (ChainSize, u32)>) {
        for (size, _) in chains {
            self.pages.entry(size).or_insert(self.slow);
        }
    }

    /// As `TextureTable::prepare_page`: what is written in place needs none.
    fn prepare_page(&mut self, slot: u32, chain: ChainSize, _: u32) -> bool {
        let shown = self.slots.get(&slot).expect("a slot in use");
        if shown.as_ref().is_some_and(|sent| sent.size() == chain) {
            return true;
        }
        let left = self.pages.entry(chain).or_insert(self.slow);
        let there = *left == 0;
        if self.slow == 1 {
            *left = 0;
        }
        there
    }

    fn send(&mut self, slot: u32, u: &mut PendingUpload, keep_side: u32) -> bool {
        if self.full.is_some() {
            self.refused += 1;
            return false;
        }
        assert!(u.staged.is_none(), "there is no staging memory here");
        let sent = Sent {
            id: u.id,
            epoch: u.epoch,
            level: u.discard,
            from: u.from,
            look: Look::of(&u.mips, (u.alpha, u.alpha_channel)),
        };
        // (as the renderer does: it owns the large levels from now on)
        for (w, h, texels) in &mut u.mips {
            if (*w).max(*h) > keep_side {
                drop(std::mem::take(texels));
            }
        }
        self.given.push(sent.clone());
        *self.slots.get_mut(&slot).expect("a slot in use") = Some(sent);
        true
    }

    fn retry_after_refusal(&self) -> Option<Instant> {
        self.full
    }
}

/// A request that the server has, and how it answers once it has begun to.
struct Asked {
    key: u64,
    texture: usize,
    version: usize,
    /// The first byte asked for.
    from: usize,
    cancelled: bool,
    reply: Option<Reply>,
}

#[derive(Clone, Copy)]
struct Reply {
    status: u16,
    start: usize,
    end: usize,
    /// Where it has come to, and the length at which its bytes are looked at
    /// again (`Shop::grows`).
    at: usize,
    look: usize,
}

struct Network {
    dice: Dice,
    asked: Vec<Asked>,
    /// All that it was ever asked for, by key: of which texture, from which
    /// byte on, and what the disk had of it then.
    heard: BTreeMap<u64, (usize, usize, String)>,
    /// What the workers leave to the frame.
    back: Vec<FetchResult>,
    /// The lengths at which the first bytes of each file were ever held.
    lengths: BTreeMap<(usize, usize), BTreeSet<usize>>,
    /// The textures that an error may have left short of bytes since they last
    /// began: their line broke behind some, which are lost, or their first
    /// picture had to make do with what was held (`Storm::frame`).
    left_short: BTreeSet<usize>,
}

impl Network {
    /// Everything that is asked for is answered, with no error.
    fn answers(&mut self, shop: &Arc<Shop>) {
        for asked in std::mem::take(&mut self.asked) {
            let whole = WORLD[asked.texture].files[asked.version].len();
            let reply = asked.reply.unwrap_or(Reply {
                status: 206,
                start: asked.from,
                end: whole,
                at: 0,
                look: 0,
            });
            self.ends(shop, &asked, reply);
        }
    }

    /// Some of the requests go on.
    fn goes_on(&mut self, shop: &Arc<Shop>) {
        for mut asked in std::mem::take(&mut self.asked) {
            if self.dice.once_in(2) || !self.goes_on_with(shop, &mut asked) {
                self.asked.push(asked);
            }
        }
    }

    /// True once it is answered.
    fn goes_on_with(&mut self, shop: &Arc<Shop>, asked: &mut Asked) -> bool {
        let Made { files, nature, .. } = &WORLD[asked.texture];
        let file = &files[asked.version];
        let dice = &mut self.dice;
        let Some(reply) = &mut asked.reply else {
            if asked.cancelled && !dice.once_in(3) {
                self.fails(shop, asked, 0, true);
                return true;
            }
            if *nature == Nature::Missing {
                let status = dice.one_of(&[403, 404]);
                self.fails(shop, asked, status, false);
                return true;
            }
            match dice.below(60) {
                0..=4 => self.fails(shop, asked, 503, false),
                // (a mistake of the server, who has it)
                5 => self.fails(shop, asked, 404, false),
                // (nothing, not even an error)
                6 => self.gives(shop, asked, (206, asked.from), false, Vec::new()),
                // (what does not follow what is held)
                7 => self.gives(shop, asked, (206, asked.from + 5), false, file[..64.min(file.len())].to_vec()),
                // (there is no more, to one who has everything and does not
                // know it)
                8..=20 if asked.from + 1 == file.len() => self.gives(shop, asked, (416, 0), true, Vec::new()),
                n => {
                    let whole = n < 28;
                    let held = asked.from + usize::from(asked.from > 0);
                    let end = match dice.below(4) {
                        _ if whole => file.len(),
                        0 => file.len(),
                        1 => held + 1 + dice.below(700),
                        _ => dice.below(file.len()),
                    };
                    let start = if whole { 0 } else { asked.from };
                    asked.reply = Some(Reply {
                        status: if whole { 200 } else { 206 },
                        start,
                        // (one new byte at least)
                        end: end.max(held + 1).min(file.len()),
                        at: start,
                        look: 1,
                    });
                    return false;
                }
            }
            return true;
        };
        match dice.below(12) {
            // (the line breaks)
            0 => {
                if reply.at > reply.start {
                    self.left_short.insert(asked.texture);
                }
                self.fails(shop, asked, 0, false);
            }
            1..=6 if reply.at < reply.end => {
                reply.at += 1 + dice.below(reply.end - reply.at);
                let length = (!dice.once_in(4)).then_some(reply.end - reply.start);
                if reply.at - reply.start >= reply.look {
                    self.lengths.entry((asked.texture, asked.version)).or_default().insert(reply.at);
                    reply.look = shop.grows(&aurora_net::Growing {
                        key: asked.key,
                        status: reply.status,
                        offset: reply.start as u64,
                        body: &file[reply.start..reply.at],
                        length,
                    });
                }
                return false;
            }
            _ => {
                let reply = *reply;
                self.ends(shop, asked, reply);
            }
        }
        true
    }

    fn ends(&mut self, shop: &Arc<Shop>, asked: &Asked, reply: Reply) {
        let Made { files, nature, .. } = &WORLD[asked.texture];
        if *nature == Nature::Missing {
            return self.fails(shop, asked, 404, false);
        }
        let file = &files[asked.version];
        self.lengths.entry((asked.texture, asked.version)).or_default().insert(reply.end);
        let body = file[reply.start..reply.end].to_vec();
        self.gives(shop, asked, (reply.status, reply.start), reply.end == file.len(), body);
    }

    fn gives(&mut self, shop: &Arc<Shop>, asked: &Asked, (status, offset): (u16, usize), complete: bool, body: Vec<u8>) {
        self.back.extend(shop.take(FetchResult {
            key: asked.key,
            status,
            complete,
            offset: offset as u64,
            total: None,
            data: Ok(body),
            cancelled: false,
        }));
    }

    fn fails(&mut self, shop: &Arc<Shop>, asked: &Asked, status: u16, cancelled: bool) {
        self.back.extend(shop.take(FetchResult {
            key: asked.key,
            status,
            complete: false,
            offset: 0,
            total: None,
            data: Err(format!("status {status}")),
            cancelled,
        }));
    }
}

/// Who shows a texture: on how many faces, how, and how large.
#[derive(Clone, Copy, Debug)]
struct Use {
    faces: u32,
    how: How,
    px: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    /// Used, and seen by nobody.
    Nobody,
    Scene,
    Scenery,
    Remote,
    /// An avatar that does not show yet waits for it.
    Waited,
    /// Out of view.
    Away,
    Fixed,
    Boosted,
}

impl Use {
    fn any(dice: &mut Dice) -> Self {
        use How::*;
        Self {
            faces: 0,
            how: dice.one_of(&[
                Nobody, Scene, Scene, Scene, Scene, Scenery, Scenery, Remote, Remote, Waited, Away, Fixed, Boosted,
            ]),
            px: dice.one_of(&[3.0, 20.0, 60.0, 130.0, 300.0, 700.0, 1500.0]),
        }
    }

    fn seen(&self) -> bool {
        !matches!(self.how, How::Nobody | How::Away)
    }
}

/// What the disk is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disk {
    Pack,
    /// One that takes nothing.
    Stuck,
    /// The files of the versions before the pack.
    Files,
}

struct Storm {
    seed: u64,
    dice: Dice,
    /// For the maps and the silences: the seeds of before them play the same
    /// events still.
    aside: Dice,
    b: RefreshBench,
    card: Card,
    network: Network,
    disk: Disk,
    /// The version that the server has of each texture.
    server: Vec<usize>,
    /// Those whose record was damaged.
    spoilt: BTreeSet<usize>,
    /// The epoch of its entry, and the version whose pictures it is to show.
    known: HashMap<usize, (u32, usize)>,
    uses: BTreeMap<usize, Use>,
    /// What the faces that use it read it as: a color once two of them differ.
    roles: BTreeMap<usize, ReadAs>,
    place: usize,
    /// A teleport to there, granted or only asked for.
    trip: Option<(usize, bool)>,
    /// How far its clock is ahead of the real one.
    ahead: Duration,
    /// The room that the card has for the textures.
    target: u64,
    hidden: bool,
    adaptive: bool,
    slots: u32,
    frames: u64,
    pictures: usize,
    /// The frames that did without a silent disk, and the maps that became a
    /// color because one more face read them as something else.
    met: [u64; 2],
    /// What happened last.
    told: VecDeque<String>,
}

impl Drop for Storm {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let told: Vec<String> = self.told.drain(..).collect();
            eprintln!(
                "storm {} ({:?}, frame {}): {}",
                self.seed,
                self.disk,
                self.frames,
                told.join("\n  ")
            );
        }
    }
}

impl Storm {
    fn new(seed: u64) -> Self {
        let mut dice = Dice(seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
        let disk = dice.one_of(&[Disk::Pack, Disk::Pack, Disk::Pack, Disk::Pack, Disk::Stuck, Disk::Files]);
        let mut b = match disk {
            Disk::Pack => RefreshBench::with_pack(),
            Disk::Stuck => RefreshBench::over(Some(texture_pack::Bench::stuck())),
            Disk::Files => RefreshBench::over(None),
        };
        if dice.once_in(3) {
            b.one_worker();
        }
        std::fs::create_dir_all(b.dir.join("objects")).expect("a folder");
        std::fs::create_dir_all(b.dir.join("tex")).expect("a folder");
        b.s.enter_grid("a grid", false);
        // (without a share, all the textures have the room that they ask for)
        b.s.share = (!dice.once_in(3)).then(Share::default);
        b.s.set_scene_priority(dice.once_in(2));
        (b.s.follow_growth, b.s.promote_visible) = (!dice.once_in(4), !dice.once_in(4));
        let slots = dice.one_of(&[5, 100, 100, 100]);
        let card = Card::new(slots, dice.one_of(&[0, 1, 4]));
        let network = Network {
            dice: Dice(dice.roll()),
            asked: Vec::new(),
            heard: BTreeMap::new(),
            back: Vec::new(),
            lengths: BTreeMap::new(),
            left_short: BTreeSet::new(),
        };
        let adaptive = dice.once_in(3);
        Self {
            seed,
            dice,
            aside: Dice(!seed),
            b,
            card,
            network,
            disk,
            server: vec![0; WORLD.len()],
            spoilt: BTreeSet::new(),
            known: HashMap::new(),
            uses: BTreeMap::new(),
            roles: BTreeMap::new(),
            place: 0,
            trip: None,
            ahead: Duration::ZERO,
            target: 1 << 30,
            hidden: false,
            adaptive,
            slots,
            frames: 0,
            pictures: 0,
            met: [0; 2],
            told: VecDeque::new(),
        }
    }

    fn now(&self) -> Instant {
        Instant::now() + self.ahead
    }

    fn tells(&mut self, what: String) {
        if self.told.len() == 60 {
            self.told.pop_front();
        }
        self.told.push_back(format!("{}: {what}", self.frames));
    }

    /// Two textures of three are in a place.
    fn has(place: usize, texture: usize) -> bool {
        !(texture + place).is_multiple_of(3)
    }

    /// What one more face reads a texture as: most often as the others do. (The
    /// one that the server does not have is a relief.)
    fn reads(&mut self, texture: usize) -> ReadAs {
        let all = [ReadAs::Color, ReadAs::Relief, ReadAs::Surface, ReadAs::Shine, ReadAs::Glow];
        let any = self.aside.one_of(&all);
        if self.aside.once_in(4) {
            any
        } else {
            all[(texture + 1) % all.len()]
        }
    }

    fn comes(&mut self, texture: usize) {
        let Made { id, nature, .. } = &WORLD[texture];
        let source = match nature {
            Nature::Bake => TexSource::Bake {
                url: "https://offline.invalid/a bake".to_owned(),
            },
            _ => TexSource::Asset,
        };
        let read_as = self.reads(texture);
        let slot = self.b.s.acquire_as(&mut self.card, *id, source, read_as);
        let role = self.roles.entry(texture).or_insert(read_as);
        if *role != read_as {
            self.met[1] += u64::from(*role != ReadAs::Color);
            *role = ReadAs::Color;
        }
        // (without a slot, white for a color, what stands in for another map)
        let drawn = match self.b.s.entries[id].slot {
            NO_SLOT if read_as != ReadAs::Color => read_as.stand_in(),
            slot => slot,
        };
        assert_eq!(slot, drawn, "{texture} read as {read_as:?}");
        let any = Use::any(&mut self.dice);
        let seen = self.uses.entry(texture).or_insert(any);
        seen.faces += 1;
        let told = format!("{texture} comes {seen:?}, read as {read_as:?}");
        self.tells(told);
    }

    fn goes(&mut self, texture: usize) {
        let Some(seen) = self.uses.get_mut(&texture) else { return };
        self.b.s.release(&WORLD[texture].id);
        seen.faces -= 1;
        if seen.faces == 0 {
            self.uses.remove(&texture);
            self.roles.remove(&texture);
        }
        self.tells(format!("{texture} goes"));
    }

    fn all_go(&mut self, of: impl Fn(usize) -> bool) {
        let going: Vec<usize> = self.uses.keys().copied().filter(|texture| of(*texture)).collect();
        for texture in going {
            while self.uses.contains_key(&texture) {
                self.goes(texture);
            }
        }
    }

    /// The sizes on screen are noted, and the pass over them made.
    fn looks(&mut self, pass: bool) {
        let s = &mut self.b.s;
        for (&texture, &Use { how, px, .. }) in &self.uses {
            let id = &WORLD[texture].id;
            match how {
                How::Nobody => {}
                How::Scene => s.note_usage(id, px),
                How::Scenery => s.note_scenery_usage(id, px),
                How::Remote => s.note_remote_usage(id, px),
                How::Waited => s.note_usage_waited(id, px, 2.0 * px, true),
                How::Away => s.note_usage_away(id, px),
                How::Fixed => s.note_usage_fixed(id, px),
                How::Boosted => s.note_usage_boosted(id, px),
            }
        }
        if pass {
            let now = Instant::now() + self.ahead;
            s.recompute_wants_with(true, now);
            s.look_around(now);
        }
    }

    /// Time goes by at once, for whatever waits.
    fn passes(&mut self, by: Duration) {
        self.ahead += by;
        let now = Instant::now();
        // (what the streamer reads the clock for by itself comes nearer)
        let due = |at: &mut Instant| *at = if *at <= now + by { (*at).min(now) } else { *at - by };
        let s = &mut self.b.s;
        for e in s.entries.values_mut() {
            e.retry_at.iter_mut().for_each(due);
        }
        s.evicted_gone.values_mut().for_each(due);
        s.awaited.iter_mut().for_each(|(at, _)| due(at));
        s.silent.iter_mut().for_each(due);
        // (it counts once it is past too: `HOPE_EACH`)
        s.hope = s.hope.and_then(|at| at.checked_sub(by));
        self.card.full.iter_mut().for_each(due);
    }

    /// From now on the disk gives none of the records that it has, or gives them
    /// again.
    fn disk_stops(&mut self, stops: bool) {
        let Some(shop) = self.b.s.shop.as_ref().filter(|_| self.disk == Disk::Pack) else {
            return;
        };
        if stops {
            // (one that is still to be written is read from memory)
            self.b.cache().written();
        }
        shop.mute.store(stops, AtomicOrdering::Relaxed);
        self.tells(format!("the disk is silent: {stops}"));
    }

    fn travels(&mut self) {
        let now = self.now();
        let step = match self.trip {
            None => {
                let to = self.dice.below(PLACES.len());
                self.trip = Some((to, false));
                Travel::Asked((!self.dice.once_in(5)).then_some(PLACES[to]))
            }
            Some(_) if self.dice.once_in(6) => {
                self.trip = None;
                Travel::Refused
            }
            Some((to, false)) => {
                self.trip = Some((to, true));
                Travel::Granted(PLACES[to])
            }
            Some((to, true)) => {
                (self.trip, self.place) = (None, to);
                Travel::Arrived(PLACES[to])
            }
        };
        self.b.s.travels(step, &self.b.jobs, now);
        self.tells(format!("travel {step:?}"));
        if let Travel::Arrived(_) = step {
            if self.adaptive {
                self.b.s.adaptive.arrive(now);
            }
            let place = self.place;
            self.all_go(|texture| !Self::has(place, texture));
            for texture in (0..WORLD.len()).filter(|texture| Self::has(place, *texture)) {
                if !self.dice.once_in(3) {
                    self.comes(texture);
                }
            }
        }
    }

    fn happens(&mut self) {
        let any = self.dice.below(WORLD.len());
        match self.dice.below(44) {
            0..=9 if Self::has(self.place, any) => self.comes(any),
            10..=14 => self.goes(any),
            15..=22 => {
                for _ in 0..4 {
                    let any = self.dice.below(WORLD.len());
                    if let Some(seen) = self.uses.get_mut(&any) {
                        *seen = Use {
                            faces: seen.faces,
                            ..Use::any(&mut self.dice)
                        };
                        let told = format!("{any} is seen {seen:?}");
                        self.tells(told);
                    }
                }
            }
            23..=25 => {
                if self.server[any] + 1 < VERSIONS {
                    self.server[any] += 1;
                    self.b.s.refresh(&WORLD[any].id);
                    self.tells(format!("{any} is refreshed"));
                }
            }
            26..=28 => {
                let by = Duration::from_millis(self.dice.one_of(&[200, 2_500, 9_000, 61_000, 700_000]));
                self.passes(by);
                self.tells(format!("{by:?} go by"));
            }
            29..=32 => self.travels(),
            33 | 34 => {
                self.target = self.dice.one_of(&[40 << 10, 400 << 10, 2 << 20, 1 << 30, 1 << 30]);
                self.tells(format!("room for {} KB", self.target >> 10));
            }
            35 => {
                let at = Instant::now() + Duration::from_secs(1);
                self.card.full = if self.card.full.is_none() { Some(at) } else { None };
                self.tells(format!("the card is full: {}", self.card.full.is_some()));
            }
            36 => {
                self.card.crowded = !self.card.crowded;
                self.tells(format!("the card is crowded: {}", self.card.crowded));
            }
            37 => {
                let px = self.dice.one_of(&[512, 1024, 2048]);
                self.b.s.set_max_resolution(px);
                self.b.s.full_resolution = self.dice.once_in(3);
                self.tells(format!("{px} pixels at most, photo {}", self.b.s.full_resolution));
            }
            38 if self.dice.once_in(3) => {
                self.card = Card::new(self.slots, self.card.slow);
                self.b.s.gpu_reset_into(&mut self.card);
                self.tells("a new card".to_owned());
            }
            39 if self.uses.contains_key(&SHAPE) => {
                self.b.s.want_sculpt(&WORLD[SHAPE].id);
                self.tells("a shape".to_owned());
            }
            40 => {
                self.b.s.missing.asked.lock().push(WORLD[any].id);
                self.tells(format!("the file of {any} is asked for"));
            }
            41 if self.disk == Disk::Pack && WORLD[any].sound() => {
                let file = &WORLD[any].files[self.server[any]];
                self.b.cache().damage(WORLD[any].id, file, 0);
                self.spoilt.insert(any);
                self.tells(format!("the record of {any} is damaged"));
            }
            42 => {
                let on = !self.b.s.scene_priority;
                self.b.s.set_scene_priority(on);
            }
            43 => {
                self.hidden = !self.hidden;
                self.tells(format!("the window is hidden: {}", self.hidden));
            }
            _ => {}
        }
    }

    /// A frame of the viewer, with what the network does meanwhile.
    fn frame(&mut self, calm: bool) {
        self.frames += 1;
        let (now, frame) = (self.now(), Duration::from_millis(self.dice.one_of(&[4, 16, 90])));
        let together = !calm && self.dice.once_in(2);
        // (a camera that moves has less asked for, `texture_loading.rs`)
        let (moving, late) = (self.dice.once_in(20) && !calm, self.dice.once_in(3));
        let tidy = calm || self.dice.once_in(12);
        for key in &self.b.s.dropped {
            let asked = self.network.asked.iter_mut().filter(|asked| asked.key == *key);
            asked.for_each(|asked| asked.cancelled = true);
        }
        let back = std::mem::take(&mut self.network.back);
        let shop = self.b.s.shop.clone();
        let Storm {
            b,
            card,
            network,
            target,
            hidden,
            adaptive,
            ..
        } = self;
        let make_do = std::thread::scope(|scope| {
            if let Some(shop) = shop.filter(|_| together) {
                scope.spawn(move || network.goes_on(&shop));
            }
            let (s, jobs) = (&mut b.s, &b.jobs);
            for reply in back {
                s.on_fetch(reply);
            }
            for result in b.results.try_iter() {
                s.on_job(result);
            }
            s.take_finished(Duration::from_millis(if late { 0 } else { 50 }));
            s.adaptive.tick(now, *adaptive && !s.full_resolution, moving);
            s.update(jobs, &b.fetcher, ONLINE);
            // (after a failure the first picture is made by the usual rule,
            // `after_failure` in `TextureStreamer::update`. That one may call a
            // lossless file finished with a quarter of the bytes that the early
            // rule asks for: no more of them are asked for at that size)
            let makes_do = |texture: &usize| {
                let failed = |e: &&Entry| e.failures > 0 && e.decoded.is_none() && !e.data.is_empty();
                let Some(e) = s.entries.get(&WORLD[*texture].id).filter(failed) else {
                    return false;
                };
                let picture = e.usual_picture();
                let enough = |info| early::enough(info, &e.data, e.complete, picture.level);
                picture.from == FINISHED && e.info.as_ref().is_some_and(|info| !enough(info))
            };
            let make_do: Vec<usize> = (0..WORLD.len()).filter(makes_do).collect();
            s.reduce(frame, |slot, levels, waited| card.shrink(slot, levels, waited));
            card.frame();
            s.upload_in(card, jobs, UploadBudget::for_frame(frame));
            // (now: what leaves in this very frame may be back at its end, as a
            // new one, for a teleport)
            for sent in &card.given {
                let texture = sent.id.as_u128() & 0xFF;
                assert_eq!(s.entries[&sent.id].epoch, sent.epoch, "{texture}: a picture of before the refresh");
            }
            // `maintain`
            s.background.update(now, !*hidden, *hidden, false);
            let live = card.bytes();
            let short = s.press_share(
                now,
                fit::Card {
                    target: *target,
                    pages: live + live / 4,
                    live,
                    usage: 0,
                    budget: 0,
                    refused: card.refused,
                },
            );
            if let Some(share) = &mut s.share {
                share.forget_refusal(now);
            }
            let after = if short { Duration::from_secs(1) } else { s.evict_after };
            let entries = &s.entries;
            let leave = eviction_round(&mut s.unused, now, after, |id, since| evictable(entries, id, since));
            s.evict(card, leave);
            s.give_slots(card, now);
            jobs.discard(std::mem::take(&mut s.evicted));
            if tidy {
                s.save_files(jobs, now);
                s.let_files_go(now);
            }
            let room = Room {
                slots: card.left.len(),
                bytes: live,
            };
            s.travel_on(card, jobs, room, now);
            make_do
        });
        self.network.left_short.extend(make_do);
        let silent = self.b.s.silent.is_some_and(|until| Instant::now() < until);
        self.met[0] += u64::from(silent);
        // (by what was known of them before this frame: see above)
        self.compares();
        self.hears();
        self.checks();
    }

    /// What it now asks the server for, and which version each entry is of.
    fn hears(&mut self) {
        let of = |id: &Uuid| WORLD.iter().position(|made| made.id == *id).expect("a texture of the world");
        for (id, e) in &self.b.s.entries {
            let texture = of(id);
            let known = self.known.entry(texture).or_insert((e.epoch.wrapping_sub(1), 0));
            if known.0 != e.epoch {
                *known = (e.epoch, self.server[texture]);
                // (it begins again, and asks for all that it needs)
                self.network.left_short.remove(&texture);
            }
        }
        for (&key, id) in &self.b.s.by_fetch_key {
            if self.network.heard.contains_key(&key) {
                continue;
            }
            let (texture, e) = (of(id), &self.b.s.entries[id]);
            let from = next_range(e.data.len(), usize::MAX).start as usize;
            let there = format!("want {}, {}", e.want, self.on_the_disk(id));
            self.network.heard.insert(key, (texture, from, there));
            self.network.asked.push(Asked {
                key,
                texture,
                version: self.known[&texture].1,
                from,
                cancelled: false,
                reply: None,
            });
        }
    }

    /// What the disk has of a texture, and what may keep the streamer from it.
    fn on_the_disk(&self, id: &Uuid) -> String {
        let s = &self.b.s;
        let of = |whole: bool| crate::cache::size(TextureStreamer::cache_path(&s.cache_dir, id, whole));
        let guard = s.cache_writes.invalidating.get(id).map(|p| (p.refreshing(), p.recovered.len()));
        let pack = s.cache_writes.pack.as_ref().map(|pack| texture_pack::has(pack, &[*id]));
        let files = [true, false].map(of);
        format!(
            "pack {pack:?}, files {files:?}, guard {guard:?}, silent {:?}",
            s.silent.map(|_| s.hope)
        )
    }

    /// What the disk has of it is not trusted until its next refresh
    /// (`CacheWrites::invalidate`): the marker of a rejected file was to go while
    /// another thread had the lock of the markers, which is not waited for (once in
    /// some thousand storms), or the system did not remove a file that another
    /// program had open. Nothing else may leave the guard of a refresh behind, once
    /// the workers have nothing to do. (That of bytes that were rejected stays until
    /// good ones take their place.)
    fn is_untrusted(&self, texture: usize) -> bool {
        let guard = self.b.s.cache_writes.invalidating.get(&WORLD[texture].id);
        let refresh = guard.and_then(|guard| match guard.recovered.is_empty() {
            true => Some(guard),
            false => guard.refresh.as_ref(),
        });
        refresh.is_some_and(|guard| {
            let [done, refused] = [&guard.done, &guard.refused].map(|flag| flag.load(AtomicOrdering::Acquire));
            assert!(done || refused, "{texture} is still guarded, though all that was to go is gone");
            !done
        })
    }

    /// What is held of its file, here or on the disk, does not finish the level
    /// that is wanted.
    fn lacks_bytes(&self, texture: usize) -> bool {
        let Made { id, files, .. } = &WORLD[texture];
        let (e, file) = (&self.b.s.entries[id], &files[self.known[&texture].1]);
        let (mut bytes, mut whole) = (e.data.len(), e.complete);
        if let Some(pack) = self.b.s.cache_writes.pack.as_ref().filter(|_| e.data.is_empty()) {
            // (it does not know while its thread changes its index)
            let until = Instant::now() + Duration::from_secs(60);
            let has = loop {
                if let Some(Ok(has)) = texture_pack::has(pack, &[*id]).pop() {
                    break has;
                }
                assert!(Instant::now() < until, "the pack never answers");
                std::thread::yield_now();
            };
            if has.finest.is_some_and(|finest| finest <= e.want) {
                return false;
            }
            (bytes, whole) = has.file.unwrap_or_default();
        }
        let info = aurora_assets::j2k_info(file).expect("a texture");
        !early::enough(&info, &file[..bytes], whole, e.want)
    }

    /// Every picture that the card was given is that of its file.
    fn compares(&mut self) {
        for sent in std::mem::take(&mut self.card.given) {
            let texture = WORLD.iter().position(|made| made.id == sent.id).expect("a texture of the world");
            let (epoch, version) = self.known[&texture];
            assert_eq!(epoch, sent.epoch, "{texture}: a picture of an entry that nobody knew");
            self.pictures += 1;
            if self
                .ways(texture, version, &sent)
                .any(|way| made(way).is_some_and(|made| *made.0 == sent.look))
            {
                continue;
            }
            // (which one is it, then?)
            let mut like = Vec::new();
            for version in 0..VERSIONS {
                for &length in self.network.lengths.get(&(texture, version)).into_iter().flatten() {
                    if made((texture, version, sent.level, length)).is_some_and(|made| *made.0 == sent.look) {
                        like.push((version, length));
                    }
                }
            }
            panic!(
                "{texture}: level {} made from {} bytes is not the one of its file (version {version}, {} bytes, lengths {:?}); it is that of {like:?}: {:?}",
                sent.level,
                sent.from as isize,
                WORLD[texture].files[version].len(),
                self.network.lengths.get(&(texture, version)),
                sent.look,
            );
        }
    }

    /// The first bytes that a picture may be made of.
    fn ways(&self, texture: usize, version: usize, sent: &Sent) -> impl Iterator<Item = Way> {
        let file = &WORLD[texture].files[version];
        let info = aurora_assets::j2k_info(file);
        let level = sent.level;
        let enough = |length: usize| {
            length == file.len() || info.is_some_and(|info| level > 0 && length >= aurora_assets::bytes_for_discard(&info, level))
        };
        let lengths: Vec<usize> = match sent.from {
            FINISHED => {
                let held = self.network.lengths.get(&(texture, version)).into_iter().flatten().copied();
                held.filter(|length| enough(*length)).collect()
            }
            from => vec![from.min(file.len())],
        };
        lengths.into_iter().rev().map(move |length| (texture, version, level, length))
    }

    /// What it counts and lists is what its entries say, what they show is what
    /// the card shows, and what stands in for the others is that of their map.
    fn checks(&self) {
        let s = &self.b.s;
        assert_eq!(s.counts, walked(s));
        let mut slots = 0;
        for (id, e) in &s.entries {
            let name = || format!("{:x} {}", id.as_u128() & 0xFF, s.describe(id));
            assert!(e.queued || !e.has_work(), "{} has something to do and is not listed", name());
            if e.slot == NO_SLOT {
                continue;
            }
            slots += 1;
            let shown = self.card.slots.get(&e.slot);
            let shown = shown.unwrap_or_else(|| panic!("{} has a slot of nobody", name()));
            match (e.decoded, shown) {
                (Some(level), Some(sent)) => {
                    let of_the_card = (sent.id, sent.epoch, sent.level, sent.from);
                    assert_eq!((*id, e.epoch, level, e.made_from), of_the_card, "{}", name());
                    let (w, h, _) = sent.look.mips[0];
                    assert_eq!(e.gpu_size, (w, h), "{}", name());
                    assert_eq!(s.alpha_by_slot.get(e.slot as usize), Some(&sent.look.alpha.0), "{}", name());
                }
                (Some(level), None) => panic!("{} shows nothing, and believes that it shows {level}", name()),
                (None, Some(sent)) => assert_ne!(sent.epoch, e.epoch, "{} does not know what it shows", name()),
                (None, None) => {}
            }
            // (one that nobody uses any more stays as it was read)
            let role = self.roles.get(&((id.as_u128() & 0xFF) as usize));
            let role = role.copied().unwrap_or(e.read_as);
            let (stands, missing) = self.card.stands[&e.slot];
            assert_eq!([e.read_as, stands], [role; 2], "{}", name());
            if shown.is_none() && role == ReadAs::Relief {
                // (that grey turns the light on it inside out)
                assert!(!missing, "{} is a relief in the missing grey", name());
            } else if shown.is_none() && e.unavailable() {
                // (or the card is told of it at the next frame)
                assert!(missing || s.unavailable.contains(id), "{} is not in the missing grey", name());
            }
        }
        assert_eq!(slots, self.card.slots.len(), "slots of nobody");
        // the best picture of each texture that waits, unless it is to be
        // dropped or its slot has a layer of its size
        let mut layers: HashMap<ChainSize, u32> = HashMap::new();
        for (id, best) in &s.uploads.finest {
            let Some(e) = s.entries.get(id).filter(|e| e.slot != NO_SLOT) else {
                continue;
            };
            let goes = !e.refresh && e.epoch == best.epoch && best.picture.beats(e.shown());
            let size = best.chain.expect("a picture");
            if goes && self.card.slots[&e.slot].as_ref().map(Sent::size) != Some(size) {
                *layers.entry(size).or_default() += 1;
            }
        }
        assert_eq!(s.uploads.chains, layers, "the layers that will be taken");
    }

    /// What is under way. Without any of it the workers have nothing left but
    /// what goes to the disk, the list of a place that comes from it, and memory
    /// to free: none of these needs a frame.
    fn under_way(&self) -> Option<String> {
        let s = &self.b.s;
        let counts = [
            ("decodes", s.decodes),
            ("requests", s.by_fetch_key.len()),
            ("uploads", s.uploads.len()),
            ("unfiled", s.unfiled.len()),
            ("results", usize::from(s.results_wait())),
            ("replies", self.network.back.len()),
            ("forgotten", s.forgotten.len()),
        ];
        if let Some((what, n)) = counts.into_iter().find(|(_, n)| *n > 0) {
            return Some(format!("{n} {what}"));
        }
        let busy = s.entries.iter().find(|(_, e)| e.busy());
        busy.map(|(id, _)| format!("{:x} {}", id.as_u128() & 0xFF, s.describe(id)))
    }

    /// What is left to do, but for what an error keeps waiting of a texture
    /// that cannot be had.
    fn left_to_do(&self) -> Option<String> {
        let (s, now) = (&self.b.s, Instant::now());
        let left = s.entries.iter().find(|(id, e)| {
            let sound = WORLD.iter().any(|made| made.id == **id && made.sound());
            // (the workers have the time for what nobody sees)
            let waits = e.waits && e.refs > 0;
            waits || (e.has_work() && (sound || e.retry_at.is_none_or(|at| at <= now)))
        });
        left.map(|(id, _)| format!("{:x} {}", id.as_u128() & 0xFF, s.describe(id)))
    }

    /// The camera stops, the server answers, the card has room: all that is
    /// left to do is done, and then nothing more.
    fn calms_down(&mut self) {
        self.tells("all is calm".to_owned());
        self.trip = None;
        let now = self.now();
        self.b.s.travels(Travel::Refused, &self.b.jobs, now);
        (self.card.full, self.card.crowded, self.hidden) = (None, false, false);
        self.target = 1 << 30;
        self.b.s.full_resolution = false;
        let mut until = Instant::now() + Duration::from_secs(60);
        let (began, mut quiet, mut steps) = (self.pictures, 0, 0u32);
        loop {
            // (the clock waits for the disk, which writes the list of a visit
            // every two minutes: a slow one would never be done with them, nor
            // the only worker free to make what nothing shows)
            let (free, workers) = (self.b.jobs.spare_workers(), self.b.jobs.workers());
            if free == workers {
                // (a share gives a level back some seconds after there is room,
                // an arrival its limit too)
                let by = if steps.is_multiple_of(8) { 700 } else { 5 };
                steps += 1;
                // (what cannot be had is not asked for again and again)
                let never = WORLD.iter().filter(|made| !made.sound()).map(|made| made.id);
                let waits: Vec<_> = never.filter_map(|id| Some((id, self.b.s.entries.get(&id)?.retry_at))).collect();
                self.passes(Duration::from_secs(by));
                for (id, at) in waits {
                    if let Some(e) = self.b.s.entries.get_mut(&id) {
                        e.retry_at = at;
                    }
                }
            }
            self.looks(true);
            self.frame(true);
            if let Some(shop) = self.b.s.shop.clone() {
                self.network.answers(&shop);
            }
            let under_way = self.under_way();
            let over = under_way.is_none();
            let restless = under_way.or_else(|| self.left_to_do());
            if over {
                // (the workers end what they have before the next frame: each
                // one gives everything again to a disk that takes nothing, on
                // threads that a full machine leaves little time to, and the
                // clock waits for them. This time does not count)
                let since = Instant::now();
                self.waits_for_jobs();
                until += since.elapsed();
            }
            quiet = match &restless {
                Some(_) => 0,
                None => quiet + u32::from(free == workers),
            };
            if quiet > 12 {
                break;
            }
            let what = restless.unwrap_or_default();
            assert!(Instant::now() < until, "never at rest ({free} of {workers} workers free): {what}");
            if quiet == 0 {
                std::thread::sleep(Duration::from_micros(300));
            }
        }
        // (a first picture, a finer one, and one more for each error at worst)
        let made = self.pictures - began;
        assert!(made <= 6 * WORLD.len(), "{made} pictures to be at rest");
        self.finds();
    }

    /// Everything seen is shown as its size asks, by its last picture.
    fn finds(&self) {
        let s = &self.b.s;
        for (&texture, seen) in &self.uses {
            let Made { id, files, .. } = &WORLD[texture];
            let e = &s.entries[id];
            let name = || format!("{texture} {seen:?} {}", s.describe(id));
            if !WORLD[texture].sound() || !(seen.seen() || e.keep_pixels) {
                continue;
            }
            assert!(e.decoded.is_some_and(|level| level <= e.want), "{}", name());
            // (or by one that its bytes made finer, and as good at that size)
            let last = if e.keep_pixels {
                e.made_from == FINISHED
            } else {
                !e.provisional(e.want)
            };
            assert!(last, "{}", name());
            let info = aurora_assets::j2k_info(&files[0]).expect("a texture");
            let full = info.width.max(info.height) as f32;
            let most = if seen.how == How::Boosted {
                2048.0
            } else {
                cap_px(s.max_resolution())
            };
            let size = if seen.how == How::Fixed { seen.px } else { seen.px.min(most) };
            let want = if e.keep_pixels {
                0
            } else {
                discard_for(full, size, Some(info.levels))
            };
            assert_eq!(e.want, want, "{}", name());
            if e.keep_pixels {
                let version = self.known[&texture].1;
                let map = e.sculpt.as_ref().unwrap_or_else(|| panic!("{} has no shape", name()));
                let (_, shape) = made((texture, version, 0, files[version].len())).expect("a picture");
                assert_eq!(print(&map.pixels), shape, "{}", name());
            }
        }
    }

    /// The disk is given what it lacks, and what it has leaves the memory.
    fn tidies_up(&mut self) {
        // (what the pack has no time to answer or to take is asked of it again
        // at the next pass: on a full machine, more than once)
        let until = Instant::now() + Duration::from_secs(60);
        for round in 0u32.. {
            let kept = self.disk != Disk::Pack || self.b.s.dirty.is_empty() || Instant::now() > until;
            if round >= 4 && kept {
                break;
            }
            if round >= 4 {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.passes(2 * RESTS + Duration::from_secs(1));
            if self.disk != Disk::Files {
                self.b.cache().settle();
            }
            let now = self.now();
            self.b.s.save_files(&self.b.jobs, now);
            self.waits_for_jobs();
            self.b.s.let_files_go(now);
        }
        self.calms_down();
    }

    fn waits_for_jobs(&self) {
        // (the workers come after all the rest: on a full machine, a job of
        // some milliseconds may wait for tens of seconds)
        let until = Instant::now() + Duration::from_secs(120);
        while self.b.jobs.idle_workers() == 0 {
            assert!(Instant::now() < until, "a job never ends");
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Nobody uses anything any more: nothing is left.
    fn leaves(&mut self) {
        self.tells("all leaves".to_owned());
        self.b.s.leave_places(&self.b.jobs);
        self.all_go(|_| true);
        for _ in 0..4 {
            self.passes(2 * UNUSED_EVICT);
            self.frame(true);
        }
        let s = &self.b.s;
        let left: Vec<String> = s.entries.keys().map(|id| s.describe(id)).collect();
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(s.counts, Counts::default());
        assert!(self.card.slots.is_empty() && self.card.left.len() == self.slots as usize);
        assert_eq!((s.decodes, s.by_fetch_key.len(), s.uploads.len(), s.unfiled.len()), (0, 0, 0, 0));
    }

    /// Plays it to its end: the pictures made, those of a record of the disk, and
    /// those of a file that began with one; then what it met (`met`).
    fn plays(mut self, frames: usize) -> [u64; 5] {
        for texture in (0..WORLD.len()).filter(|texture| Self::has(0, *texture)) {
            self.comes(texture);
        }
        for _ in 0..frames {
            for _ in 0..self.dice.below(3) {
                self.happens();
            }
            if self.aside.once_in(12) {
                let stops = self.aside.once_in(3);
                self.disk_stops(stops);
            }
            if self.dice.once_in(2) {
                let pass = self.dice.once_in(3);
                self.looks(pass);
            }
            self.frame(false);
            if let Some(shop) = &self.b.s.shop {
                // (every PC goes the same ways: those of a quick disk, and those
                // of a slow one for one storm in four)
                shop.on_a_disk_of(if self.seed % 4 == 3 { 0.009 } else { 0.0 });
            }
            if self.dice.once_in(2)
                && let Some(shop) = self.b.s.shop.clone()
            {
                if self.dice.once_in(3) {
                    // (a line so slow that the first bytes are shown)
                    shop.on_a_line(1e-4, 60.0);
                }
                self.network.goes_on(&shop);
            }
            match self.dice.below(6) {
                0 => std::thread::sleep(Duration::from_micros(500)),
                1 => std::thread::yield_now(),
                _ => {}
            }
        }
        // (whether the disk answers or not)
        self.calms_down();
        self.disk_stops(false);
        self.tidies_up();
        let uses = self.uses.clone();
        let kept: BTreeMap<usize, String> = (uses.keys())
            .map(|texture| {
                let id = &WORLD[*texture].id;
                (*texture, format!("{}, {}", self.b.s.describe(id), self.on_the_disk(id)))
            })
            .collect();
        // (these ask for what an error left them short of: their line broke once
        // what had come made their picture, and those bytes are lost; or what was
        // held at a failure had to do. A good reply since clears the failure, and
        // may have brought less than they lack: hence the note)
        let short = |texture: &usize| self.network.left_short.contains(texture) && self.lacks_bytes(*texture);
        let sound = uses.keys().copied().filter(|texture| WORLD[*texture].sound());
        let short: BTreeSet<usize> = sound.filter(short).collect();
        self.waits_for_jobs();
        let untrusted: BTreeSet<usize> = uses.keys().copied().filter(|texture| self.is_untrusted(*texture)).collect();
        self.leaves();
        // the same again: the disk has all of it
        let before = self.network.heard.clone();
        for (&texture, &seen) in &uses {
            let lacks = [&self.spoilt, &short, &untrusted].iter().any(|some| some.contains(&texture));
            if WORLD[texture].sound() && !lacks {
                self.comes(texture);
                self.uses.insert(texture, Use { faces: 1, ..seen });
            }
        }
        self.calms_down();
        if self.disk != Disk::Stuck {
            let heard = self.network.heard.iter().filter(|(key, _)| !before.contains_key(*key));
            let again: Vec<String> = heard
                .map(|(_, (texture, from, there))| {
                    let first = before.values().filter(|(t, ..)| t == texture).map(|(_, from, _)| from);
                    let (id, first) = (&WORLD[*texture].id, first.collect::<Vec<_>>());
                    let (now, disk) = (self.b.s.describe(id), self.on_the_disk(id));
                    let kept = &kept[texture];
                    format!("{texture} from {from}: {there}\n  first {first:?}, then {kept}\n  now {now}, {disk}")
                })
                .collect();
            let pack = (self.disk == Disk::Pack).then(|| self.b.cache().pack().stats());
            assert!(again.is_empty(), "a second visit asks the network: {again:#?}, {pack:?}");
        }
        self.leaves();
        // once more, of a disk that has all of it and does not answer
        if self.disk == Disk::Pack {
            self.disk_stops(true);
            for (texture, seen) in uses {
                self.comes(texture);
                self.uses.insert(texture, Use { faces: 1, ..seen });
            }
            self.calms_down();
            self.leaves();
        }
        let mut load = LoadTotals::default();
        self.b.s.meter.read_into(&mut load);
        let [silences, turned] = self.met;
        [load.decodes(), load.kept, load.resumed, silences, turned]
    }
}

/// One after the other. The pictures of all, and what they met, as
/// [`Storm::plays`] counts them.
fn storms(seeds: std::ops::Range<u64>, frames: usize) -> [u64; 5] {
    let played = seeds.map(|seed| Storm::new(seed).plays(frames));
    played.fold([0; 5], |all, one| std::array::from_fn(|n| all[n] + one[n]))
}

/// And each of the ways to a picture was taken. (How often depends on what the
/// PC has to do besides: some more when one of them was not yet.)
#[test]
fn whatever_happens_the_card_shows_what_the_files_give() {
    let mut made = storms(0..12, 250);
    let taken = |made: &[u64; 5]| made.iter().all(|made| *made > 0);
    for seed in 12..60 {
        if taken(&made) {
            break;
        }
        let more = storms(seed..seed + 1, 250);
        made = std::array::from_fn(|n| made[n] + more[n]);
    }
    assert!(taken(&made), "one of the ways was never taken: {made:?}");
}

#[test]
fn nothing_is_left_undone_nor_done_twice_after_a_storm() {
    storms(1_000..1_012, 250);
}

/// A minute of other storms, each time that it is run, or the ones of these
/// seeds: `AURORA_STORMS=<first>[,<how many>[,<frames>]]`, as long as those of
/// the minute if it does not say, so that the seed of one that failed is enough
/// to play it again.
#[test]
#[ignore = "a minute of dice"]
fn a_minute_of_storms() {
    const FRAMES: u64 = 400;
    if let Ok(asked) = std::env::var("AURORA_STORMS") {
        let mut asked = asked.split(',').map(|n| n.trim().parse::<u64>().expect("a number"));
        let first = asked.next().expect("a seed");
        let (many, frames) = (asked.next().unwrap_or(1), asked.next().unwrap_or(FRAMES));
        println!("{:?}", storms(first..first + many, frames as usize));
        return;
    }
    let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    let (began, mut played) = (Instant::now(), 0);
    while began.elapsed() < Duration::from_secs(60) {
        let seed = since * 1_000 + played;
        storms(seed..seed + 1, FRAMES as usize);
        played += 1;
    }
    println!("{played} storms from the seed {}", since * 1_000);
}

const EIGHT: ChainSize = (TexelFormat::Rgba8, 8, 8, 4);

/// Of a texture that shows nothing yet, pictures of that size wait for their
/// layer, made each `from` so many bytes. A page takes `slow` frames.
fn waiting(from: &[usize], slow: u32) -> (RefreshBench, Card) {
    let (mut b, mut card) = (RefreshBench::over(None), Card::new(0, slow));
    let (id, e) = (Uuid::from_u128(1), entry(None, 8.0));
    card.slots.insert(e.slot, None);
    b.s.entries.insert(id, e);
    for &from in from {
        b.s.on_job(JobResult::Texture {
            id,
            discard: 0,
            from,
            mips: [8, 4, 2, 1]
                .map(|side: u32| (side, side, vec![0u8; (side * side * 4) as usize]))
                .into(),
            staged: None,
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            sculpt: None,
        });
    }
    (b, card)
}

/// Of a frame whose time does not run out, however slow the machine.
fn unhurried() -> UploadBudget {
    let long = Duration::from_secs(60);
    UploadBudget {
        time: long,
        first: long,
        ..UploadBudget::for_frame(Duration::from_millis(16))
    }
}

#[test]
fn a_picture_set_aside_needs_no_page_once_a_blurred_one_has_its_layer() {
    let (mut b, mut card) = waiting(&[FINISHED, 40], 1);
    assert_eq!(b.s.uploads.queued(EIGHT), 1, "a layer for the two of them");
    b.s.upload_in(&mut card, &b.jobs, unhurried());
    // (the page came just after the finished one was set aside)
    let sent: Vec<usize> = card.given.iter().map(|sent| sent.from).collect();
    assert_eq!(sent, [40]);
    assert_eq!((b.s.uploads.len(), b.s.uploads.queued(EIGHT)), (1, 0));
}

#[test]
fn a_memory_that_recovers_has_no_page_made_of_the_sizes_that_it_cuts() {
    for stage in [Recovery::Normal, Recovery::Guard, Recovery::Reclaim] {
        let (mut b, mut card) = waiting(&[FINISHED], 1);
        b.s.foreground.stage = stage;
        // (a job still writes in its staging memory: its turn does not come)
        let mut u = b.s.uploads.pop(&mut b.s.trash).expect("a picture");
        u.held = true;
        b.s.uploads.requeue(u);
        b.s.upload_in(&mut card, &b.jobs, unhurried());
        assert_eq!(card.pages.contains_key(&EIGHT), stage == Recovery::Normal, "{stage:?}");
    }
}
