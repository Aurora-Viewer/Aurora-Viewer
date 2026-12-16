//! The XML parser's heap budget against the heap really asked for.
//!
//! The parser refuses a document once the bytes it has asked the allocator
//! to hold at once pass its budget (`xml::tree_cost`). This test binary counts
//! every allocation of its own thread and checks, on documents shaped like the
//! real ones and on the shapes a hostile server could send, that the count is
//! never under what the parse really asked for, refused documents included.
//! What the allocator adds to each block (its rounding and headers) is its
//! own, and not counted.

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

/// The most bytes `parse` held at once, beyond what was held before.
fn peak_of(parse: impl FnOnce()) -> usize {
    let before = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(before));
    parse();
    PEAK.with(Cell::get) - before
}

/// The most bytes a parse of `doc` held, with no budget.
fn measured(doc: &[u8]) -> usize {
    // (`tree_cost` parses with no budget, and drops the tree)
    peak_of(|| {
        xml::tree_cost(doc).expect("a document");
    })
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
    let mut entity_text = String::from("<r>");
    for i in 0..20_000 {
        let _ = write!(entity_text, "a&amp;b&#233;&#x1F600;{i}&lt;");
    }
    entity_text.push_str("</r>");
    // text that grows the buffer piece by piece, between comments and CDATA
    let mut growing = String::from("<r>");
    for i in 0..20_000 {
        let _ = write!(growing, "run {i} <!-- c --><![CDATA[ and ]]>");
    }
    growing.push_str("</r>");
    let mut invalid = b"<r\xFF x='\xFE&amp;\xC0'>".to_vec();
    for _ in 0..20_000 {
        invalid.extend_from_slice(b"<a\xFF k='\xF0\x9F'>t\xFF&lt;\xE2\x82<![CDATA[\xC0]]></a\xFE>");
    }
    invalid.extend_from_slice(b"</r\xFF>");
    vec![
        ("login reply", login_reply(2_000)),
        (
            "entity-heavy attribute",
            format!("<r a='{}'/>", "&amp;".repeat(100_000)).into_bytes(),
        ),
        ("entity-heavy text", entity_text.into_bytes()),
        ("growing text", growing.into_bytes()),
        ("bytes that are not UTF-8", invalid),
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
        assert!(cost >= real, "{name}: counted {cost} bytes, asked for {real}");
        // and it counts what it asks for, not more
        assert!(cost <= real + real / 10, "{name}: counted {cost} bytes, asked for {real}");
    }
}

#[test]
fn a_refused_document_never_held_more_than_its_cap() {
    for (name, doc) in shapes() {
        let cost = xml::tree_cost(&doc).expect("a document");
        for cap in [cost / 2, cost - 1, cost / 50] {
            let mut refused = None;
            let real = peak_of(|| refused = Some(xml::parse_with_max_tree(&doc, cap)));
            let refused = refused.expect("parsed");
            assert!(
                matches!(&refused, Err(e) if e.msg == xml::TOO_LARGE),
                "{name} under {cap}: {:?}",
                refused.as_ref().map(|_| ())
            );
            drop(refused);
            assert!(real <= cap, "{name}: asked for {real} bytes under a cap of {cap}");
        }
    }
}
