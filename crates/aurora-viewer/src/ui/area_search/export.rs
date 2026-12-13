//! "Export to CSV" of the right-click and Actions menu: the selected rows,
//! in the order the list shows them, as a CSV file (RFC 4180) a spreadsheet
//! opens as it is. An Aurora addition: Firestorm's Area Search has no export.
//!
//! The text is the one the columns show: under RLVa's `@shownames` the
//! residents' names are already the stand-ins there, so nothing hidden
//! leaves the viewer through a file. Numbers are written plainly (a point
//! for decimals, no unit, no thousands separator) so that a spreadsheet
//! reads them as numbers in every language.

use super::table::{Column, Row};

/// The header, then one line per row. Starts with a UTF-8 byte order mark:
/// without it Excel reads the names in the local code page.
pub(super) fn csv(rows: &[&Row]) -> String {
    let header = [
        Column::Name.label().to_owned(),
        Column::Description.label().to_owned(),
        Column::Owner.label().to_owned(),
        Column::Group.label().to_owned(),
        Column::Creator.label().to_owned(),
        Column::LastOwner.label().to_owned(),
        aurora_i18n::tr!("area-search-col-distance-metres").to_owned(),
        Column::LandImpact.label().to_owned(),
        Column::PrimCount.label().to_owned(),
        Column::Price.label().to_owned(),
        aurora_i18n::tr!("area-search-col-uuid").to_owned(),
    ];
    let mut out = String::from("\u{feff}");
    line(&mut out, &header);
    for row in rows {
        let fields = [
            if row.loaded { row.name.clone() } else { String::new() },
            row.description.clone(),
            row.owner.clone(),
            row.group.clone(),
            row.creator.clone(),
            row.last_owner.clone(),
            format!("{:.1}", row.distance),
            row.land_impact.map_or_else(String::new, |n| format!("{}", n.round() as i64)),
            row.prim_count.to_string(),
            row.price.map_or_else(String::new, |n| n.to_string()),
            row.id.to_string(),
        ];
        line(&mut out, &fields);
    }
    out
}

fn line(out: &mut String, fields: &[String]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&quoted(field));
    }
    out.push_str("\r\n");
}

/// A field as RFC 4180 writes it. Object names and descriptions are written
/// by other residents: one that starts like a formula (`=`, `+`, `-`, `@`)
/// would run as one when the file is opened in a spreadsheet, so it is
/// kept as text with a leading apostrophe.
fn quoted(field: &str) -> String {
    let formula = field.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let field = if formula { format!("'{field}") } else { field.to_owned() };
    if field.contains([',', '"', '\n', '\r']) || field.starts_with(' ') || field.ends_with(' ') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn row(name: &str) -> Row {
        let mut r = Row::default();
        r.id = Uuid::from_u128(7);
        r.name = name.into();
        r.loaded = true;
        r.owner = "Demo owner".into();
        r.distance = 12.345;
        r.land_impact = Some(2.6);
        r.prim_count = 4;
        r.price = Some(250);
        r
    }

    #[test]
    fn area_search_csv_has_a_header_and_one_line_per_row_in_order() {
        let (a, b) = (row("Chair"), row("Table"));
        let text = csv(&[&b, &a]);
        assert!(text.starts_with('\u{feff}'), "a byte order mark for Excel");
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines.len(), 4, "header, two rows and the last line ending: {lines:?}");
        assert!(lines[0].starts_with(aurora_i18n::tr!("inspect-col-item")));
        assert_eq!(lines[1], format!("Table,,Demo owner,,,,12.3,3,4,250,{}", Uuid::from_u128(7)));
        assert!(lines[2].starts_with("Chair,"));
        assert_eq!(lines[3], "");
    }

    #[test]
    fn area_search_csv_quotes_what_needs_it_and_defuses_formulas() {
        assert_eq!(quoted("plain name"), "plain name");
        assert_eq!(quoted("a, b"), "\"a, b\"");
        assert_eq!(quoted("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(quoted("two\nlines"), "\"two\nlines\"");
        assert_eq!(quoted(" padded "), "\" padded \"");
        assert_eq!(quoted("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(quoted("-5 sale"), "'-5 sale");
        assert_eq!(quoted("@home"), "'@home");
    }

    #[test]
    fn area_search_csv_leaves_unknown_values_empty() {
        let mut r = row("Pending");
        r.loaded = false;
        r.land_impact = None;
        r.price = None;
        let text = csv(&[&r]);
        let line = text.split("\r\n").nth(1).unwrap();
        assert_eq!(line, format!(",,Demo owner,,,,12.3,,4,,{}", Uuid::from_u128(7)));
    }
}
