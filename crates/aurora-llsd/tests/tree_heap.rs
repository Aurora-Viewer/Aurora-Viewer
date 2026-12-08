//! The XML parser's heap budget against the heap really asked for.
//!
//! The parser refuses a tree once its estimate of the heap held passes the
//! budget (`xml::tree_cost`). This test binary counts every allocation of its
//! own thread and checks, on documents shaped like the real ones and on the
//! dense shapes a hostile server could send, that the estimate is never under
//! the most the parse really held: the budget is a bound on memory, not a
//! guess at it.

use aurora_llsd::xml;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write as _;

/// The system allocator, counting the bytes asked for by each thread.
struct Counting;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

fn grew(bytes: usize) {
    // (a thread's counters without a destructor stay readable to its end)
    let _ = LIVE.try_with(|live| {
        let now = live.get() + bytes;
        live.set(now);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
    });
}

fn shrank(bytes: usize) {
    let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(bytes)));
}

// SAFETY: every call is handed to the system allocator unchanged; the
// counters are plain thread-local cells, which neither allocate nor unwind.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, passed on.
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            grew(layout.size());
        }
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: a block of this allocator, that is of the system's.
        unsafe { System.dealloc(block, layout) };
        shrank(layout.size());
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as `dealloc`, with the caller's new size.
        let moved = unsafe { System.realloc(block, layout, new_size) };
        if !moved.is_null() {
            // both blocks may be held while it is copied
            grew(new_size);
            shrank(layout.size());
        }
        moved
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// The most heap `xml::parse` held for `doc`, beyond what was held before.
fn measured(doc: &[u8]) -> usize {
    let before = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(before));
    // (`tree_cost` parses with no budget, and drops the tree)
    xml::tree_cost(doc).expect("a document");
    PEAK.with(Cell::get) - before
}

/// A login reply as the login server writes it (Python's xmlrpc.client: a
/// newline after each tag pair), with `folders` skeleton folders.
fn login_reply(folders: usize) -> Vec<u8> {
    let mut s = String::from("<?xml version='1.0'?>\n<methodResponse>\n<params>\n<param>\n<value><struct>\n");
    s.push_str("<member>\n<name>inventory-skeleton</name>\n<value><array><data>\n");
    for i in 0..folders {
        let _ = write!(
            s,
            "<value><struct>\n\
             <member>\n<name>folder_id</name>\n<value><string>{:08x}-0000-4000-8000-000000000000</string></value>\n</member>\n\
             <member>\n<name>parent_id</name>\n<value><string>00000001-0000-4000-8000-000000000000</string></value>\n</member>\n\
             <member>\n<name>name</name>\n<value><string>Folder {i}</string></value>\n</member>\n\
             <member>\n<name>type_default</name>\n<value><int>-1</int></value>\n</member>\n\
             <member>\n<name>version</name>\n<value><int>{}</int></value>\n</member>\n\
             </struct></value>\n",
            i + 2,
            i % 50 + 1
        );
    }
    s.push_str("</data></array></value>\n</member>\n</struct></value>\n</param>\n</params>\n</methodResponse>\n");
    s.into_bytes()
}

/// An inventory fetch reply in LLSD+XML, written without whitespace like the
/// grid's, with `items` items.
fn inventory_reply(items: usize) -> Vec<u8> {
    let uuid = |n: usize| format!("{n:08x}-0000-4000-8000-000000000000");
    let mut s = String::from("<?xml version=\"1.0\" ?><llsd><map><key>folders</key><array><map>");
    let _ = write!(s, "<key>folder_id</key><uuid>{}</uuid><key>items</key><array>", uuid(1));
    for i in 0..items {
        let _ = write!(
            s,
            "<map><key>item_id</key><uuid>{}</uuid><key>parent_id</key><uuid>{}</uuid>\
             <key>asset_id</key><uuid>{}</uuid><key>name</key><string>Item {i}</string>\
             <key>desc</key><string /><key>type</key><integer>0</integer><key>inv_type</key><integer>0</integer>\
             <key>flags</key><integer>0</integer><key>created_at</key><integer>1700000000</integer>\
             <key>permissions</key><map><key>creator_id</key><uuid>{}</uuid><key>owner_id</key><uuid>{}</uuid>\
             <key>base_mask</key><integer>2147483647</integer><key>owner_mask</key><integer>2147483647</integer>\
             <key>next_owner_mask</key><integer>581632</integer></map>\
             <key>sale_info</key><map><key>sale_type</key><integer>0</integer><key>sale_price</key><integer>0</integer></map></map>",
            uuid(i + 2),
            uuid(1),
            uuid(i + 100_000),
            uuid(7),
            uuid(8),
        );
    }
    s.push_str("</array></map></array></map></llsd>");
    s.into_bytes()
}

/// A COLLADA-like file: a few long number lists with attributes.
fn collada_like(lists: usize) -> Vec<u8> {
    let mut s = String::from("<?xml version=\"1.0\"?><COLLADA><library_geometries>");
    for g in 0..lists {
        let _ = write!(
            s,
            "<geometry id=\"g{g}\" name=\"mesh{g}\"><mesh><source id=\"s{g}\"><float_array id=\"f{g}\" count=\"3000\">"
        );
        for v in 0..3000 {
            let _ = write!(s, "{}.{} ", v % 97, v % 13);
        }
        s.push_str("</float_array></source></mesh></geometry>");
    }
    s.push_str("</library_geometries></COLLADA>");
    s.into_bytes()
}

/// `count` copies of `item` inside one root.
fn flood(item: &str, count: usize) -> Vec<u8> {
    let mut s = String::from("<r>\n");
    for _ in 0..count {
        s.push_str(item);
    }
    s.push_str("</r>");
    s.into_bytes()
}

fn shapes() -> Vec<(&'static str, Vec<u8>)> {
    let mut attrs = String::from("<r><a");
    for i in 0..20_000 {
        let _ = write!(attrs, " k{i}='v'");
    }
    attrs.push_str("/></r>");
    vec![
        ("login reply", login_reply(2_000)),
        ("inventory reply", inventory_reply(1_000)),
        ("COLLADA", collada_like(20)),
        ("pretty LLSD undef lines", flood("<undef />\n", 50_000)),
        ("one-text elements", flood("<a>x</a>", 50_000)),
        ("empty elements", flood("<a/>", 50_000)),
        ("attributes", attrs.into_bytes()),
    ]
}

#[test]
fn the_budget_is_never_under_the_heap_the_parse_holds() {
    for (name, doc) in shapes() {
        let cost = xml::tree_cost(&doc).expect("a document");
        let real = measured(&doc);
        assert!(cost >= real, "{name}: counted {cost} bytes, held {real}");
        // the allocator's share keeps it above, not far above
        assert!(cost <= 3 * real, "{name}: counted {cost} bytes, held {real}");
    }
}
