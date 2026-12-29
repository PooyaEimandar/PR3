//! Write a searchable table with a full heading for each leaf column.
//! Inputs expand horizontal header spans to their real grid columns.
use pr3_memory_sqlite::documents::MAX_DOCUMENT_BYTES;
use roxmltree::Node;

pub(super) fn word_table(table: Node<'_, '_>, ns: &str) -> Option<String> {
    let mut rows = table
        .children()
        .filter(|n| n.has_tag_name((ns, "tr")))
        .peekable();
    if !rows
        .peek()?
        .descendants()
        .any(|n| n.has_tag_name((ns, "gridSpan")))
    {
        return None;
    }
    let mut grid = Vec::new();
    let mut bytes = 0usize;
    let mut runs = 0;
    for tr in rows {
        if grid.len() >= 256
            || tr
                .children()
                .filter(|n| n.has_tag_name((ns, "trPr")))
                .flat_map(|n| n.children())
                .any(|n| n.has_tag_name((ns, "gridBefore")) || n.has_tag_name((ns, "gridAfter")))
        {
            return None;
        }
        let mut row = Vec::new();
        for tc in tr.children().filter(|n| n.has_tag_name((ns, "tc"))) {
            let mut span = 1;
            let mut text = String::new();
            for node in tc
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().namespace() == Some(ns))
            {
                match node.tag_name().name() {
                    "gridSpan" => span = node.attribute((ns, "val"))?.parse::<usize>().ok()?,
                    "tbl" | "br" | "cr" | "tab" | "hMerge" => return None,
                    "vMerge" if grid.len() > 1 || !row.is_empty() => return None,
                    "p" if !text.is_empty() => return None,
                    "t" => {
                        text.push_str(node.text().unwrap_or_default());
                        runs += 1;
                    }
                    _ => {}
                }
            }
            if span == 0 || span > 64 - row.len() || (grid.len() >= 2 && span != 1) {
                return None;
            }
            bytes = bytes.checked_add((text.len() + 1).checked_mul(span)?)?;
            if bytes > MAX_DOCUMENT_BYTES {
                return None;
            }
            row.extend(std::iter::repeat_n(text, span));
        }
        grid.push(row);
    }
    // Preserve text in wrapped rows and content controls that this grid didn't visit.
    if runs
        != table
            .descendants()
            .filter(|n| n.has_tag_name((ns, "t")))
            .count()
    {
        return None;
    }
    pr3_pdf::merged_table(&grid)
}
