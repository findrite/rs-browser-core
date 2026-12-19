//! Tables as a grid, with `rowspan` and `colspan` applied.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::text::inline_text_without;
use crate::util::{
    ancestor, attr_text, attr_u32, element_children, html_elements, is_tag, loc, Loc,
};

/// Largest grid (rows × columns) that is built; a bigger table is cut.
pub const MAX_GRID_CELLS: usize = 1_000_000;
/// Limits from the HTML standard.
const MAX_COLSPAN: u32 = 1000;
const MAX_ROWSPAN: u32 = 65534;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TablePurpose {
    /// Has header cells, a caption or a `<thead>`.
    Data,
    /// Marked `role="presentation"` or `role="none"`.
    Layout,
    /// Nothing in the markup says which.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
    pub rowspan: usize,
    pub colspan: usize,
    /// True for `<th>`.
    pub header: bool,
    pub scope: Option<String>,
    /// Text of the cell, without the text of tables nested inside it.
    pub text: String,
    pub loc: Loc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Table {
    pub caption: Option<String>,
    pub purpose: TablePurpose,
    pub rows: usize,
    pub cols: usize,
    /// Number of leading rows that belong to `<thead>`.
    pub head_rows: usize,
    pub cells: Vec<Cell>,
    /// `grid[row][col]` is the index into `cells` of the cell covering that
    /// slot, or `None` for a gap.
    pub grid: Vec<Vec<Option<usize>>>,
    /// True when this table is inside a cell of another table.
    pub nested: bool,
    /// True when the grid limit was reached and rows were left out.
    pub truncated: bool,
    pub loc: Loc,
}

impl Table {
    /// The grid as text, a spanning cell repeated in every slot it covers.
    pub fn matrix(&self) -> Vec<Vec<String>> {
        self.grid
            .iter()
            .map(|row| {
                row.iter()
                    .map(|slot| slot.map(|i| self.cells[i].text.clone()).unwrap_or_default())
                    .collect()
            })
            .collect()
    }
}

/// The rows of a table in display order: `<thead>` rows, then body rows,
/// then `<tfoot>` rows. Returns the rows and the number of head rows.
fn rows_of(snapshot: &DomSnapshot, table: u32) -> (Vec<u32>, usize) {
    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut foot = Vec::new();
    for child in element_children(snapshot, table) {
        if is_tag(snapshot, child, "tr") {
            body.push(child);
            continue;
        }
        let target = if is_tag(snapshot, child, "thead") {
            &mut head
        } else if is_tag(snapshot, child, "tbody") {
            &mut body
        } else if is_tag(snapshot, child, "tfoot") {
            &mut foot
        } else {
            continue;
        };
        target.extend(
            element_children(snapshot, child)
                .into_iter()
                .filter(|r| is_tag(snapshot, *r, "tr")),
        );
    }
    let head_rows = head.len();
    head.extend(body);
    head.extend(foot);
    (head, head_rows)
}

fn build(snapshot: &DomSnapshot, table: u32) -> Table {
    let (rows, head_rows) = rows_of(snapshot, table);
    let caption = element_children(snapshot, table)
        .into_iter()
        .find(|c| is_tag(snapshot, *c, "caption"))
        .map(|c| inline_text_without(snapshot, c, &|i| is_tag(snapshot, i, "table")))
        .filter(|t| !t.is_empty());

    let mut cells: Vec<Cell> = Vec::new();
    let mut grid: Vec<Vec<Option<usize>>> = vec![Vec::new(); rows.len()];
    let mut cols = 0usize;
    let mut used = 0usize;
    let mut truncated = false;
    'rows: for (y, row) in rows.iter().enumerate() {
        let mut x = 0usize;
        for cell in element_children(snapshot, *row) {
            let header = is_tag(snapshot, cell, "th");
            if !header && !is_tag(snapshot, cell, "td") {
                continue;
            }
            while grid[y].get(x).is_some_and(Option::is_some) {
                x += 1;
            }
            let colspan = attr_u32(snapshot, cell, "colspan")
                .filter(|n| *n > 0)
                .unwrap_or(1)
                .min(MAX_COLSPAN) as usize;
            let rowspan = match attr_u32(snapshot, cell, "rowspan") {
                // rowspan="0" runs to the end of the table.
                Some(0) => rows.len() - y,
                Some(n) => (n.min(MAX_ROWSPAN) as usize).min(rows.len() - y),
                None => 1,
            };
            if used + rowspan * colspan > MAX_GRID_CELLS {
                truncated = true;
                break 'rows;
            }
            used += rowspan * colspan;
            let id = cells.len();
            for grid_row in grid.iter_mut().skip(y).take(rowspan) {
                if grid_row.len() < x + colspan {
                    grid_row.resize(x + colspan, None);
                }
                for slot in &mut grid_row[x..x + colspan] {
                    // A cell that an earlier rowspan already covers keeps
                    // the earlier cell (overlap is an authoring error).
                    slot.get_or_insert(id);
                }
            }
            cols = cols.max(x + colspan);
            cells.push(Cell {
                row: y,
                col: x,
                rowspan,
                colspan,
                header,
                scope: attr_text(snapshot, cell, "scope").map(|s| s.to_ascii_lowercase()),
                text: inline_text_without(snapshot, cell, &|i| is_tag(snapshot, i, "table")),
                loc: loc(snapshot, cell),
            });
            x += colspan;
        }
    }
    for row in &mut grid {
        row.resize(cols, None);
    }

    let role = snapshot
        .attr(table, "role")
        .map(|r| r.trim().to_ascii_lowercase());
    let purpose = if matches!(role.as_deref(), Some("presentation" | "none")) {
        TablePurpose::Layout
    } else if caption.is_some() || head_rows > 0 || cells.iter().any(|c| c.header) {
        TablePurpose::Data
    } else {
        TablePurpose::Unknown
    };
    Table {
        caption,
        purpose,
        rows: grid.len(),
        cols,
        head_rows,
        cells,
        grid,
        nested: ancestor(snapshot, table, &["td", "th"]).is_some(),
        truncated,
        loc: loc(snapshot, table),
    }
}

/// Every table in document order, nested tables included as their own entries.
pub fn extract_tables(snapshot: &DomSnapshot) -> Vec<Table> {
    html_elements(snapshot)
        .filter(|(_, tag)| *tag == "table")
        .map(|(index, _)| build(snapshot, index))
        .collect()
}
