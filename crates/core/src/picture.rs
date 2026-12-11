//! How wide a picture in a page shows: one rule for every window it is drawn in (the desktop, a
//! phone, the web), so a picture set to 50% on one shows at 50% on the others.
//!
//! - A picture in a row of pictures (`picture_row`) fills its column: the columns' shares size
//!   the row, and the row stays side by side however narrow the page.
//! - A picture set to 25 / 50 / 75 / 100% keeps that share of its column (`share`), as the window
//!   or the device changes.
//! - Otherwise its width in pixels as set (dragged), or the file's own; never wider than the column.
use crate::model::{Block, BlockKind};

/// The narrowest a picture shows.
pub const MIN_WIDTH: f32 = 32.;

/// The width a picture asks for in a column `column` wide, before it is kept to the column:
/// its row's column, its share of the column, its width as set; None: the file's own size.
pub fn wanted_width(width: Option<f32>, share: Option<f32>, column: f32, in_row: bool) -> Option<f32> {
    if in_row { return Some(column) }
    match share.filter(|s| *s > 0. && *s <= 1.) {
        Some(s) => Some((column * s).round()),
        None => width.filter(|w| *w > 0.),
    }
}

/// The width a picture shows at: `wanted_width`, or `natural` (the visible part's own width),
/// kept between `MIN_WIDTH` and the column.
pub fn shown_width(width: Option<f32>, share: Option<f32>, natural: Option<f32>, column: f32, in_row: bool) -> Option<f32> {
    let w = wanted_width(width, share, column, in_row).or(natural.filter(|n| *n > 0.))?;
    Some(w.clamp(MIN_WIDTH, column.max(MIN_WIDTH)))
}

/// A grid whose every column holds pictures and nothing else: a row of pictures, made by
/// dropping one beside another or by inserting several at once.
pub fn picture_row(grid: &Block) -> bool {
    matches!(grid.kind, BlockKind::Grid)
        && grid.children.len() >= 2
        && grid.children.iter().all(|c| matches!(c.kind, BlockKind::Column { .. })
            && !c.children.is_empty()
            && c.children.iter().all(|b| matches!(b.kind, BlockKind::Image { .. })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RichText;

    fn pic() -> Block {
        Block::new(BlockKind::Image { src_kind: "src".into(), src: "a.png".into(), width: None, height: None, caption: None, crop: None, share: None }, RichText::default())
    }
    fn col(children: Vec<Block>) -> Block { Block::new(BlockKind::Column { ratio: 0.5 }, RichText::default()).with_children(children) }

    #[test]
    fn a_share_follows_the_column_where_pixels_do_not() {
        // 50% set on a 720 page: 360 there, half a phone's 360 column, half a wider window's.
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 720., false), Some(360.));
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 360., false), Some(180.));
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 1000., false), Some(500.));
        // dragged to 360: 360 wherever it fits, the column where it doesn't
        assert_eq!(shown_width(Some(360.), None, Some(1600.), 1000., false), Some(360.));
        assert_eq!(shown_width(Some(360.), None, Some(1600.), 300., false), Some(300.));
        // neither: the file's own width, kept to the column
        assert_eq!(shown_width(None, None, Some(200.), 720., false), Some(200.));
        assert_eq!(shown_width(None, None, Some(1600.), 720., false), Some(720.));
        assert_eq!(shown_width(None, None, None, 720., false), None);
        // nonsense shares are ignored; never narrower than MIN_WIDTH
        assert_eq!(shown_width(Some(300.), Some(0.), None, 720., false), Some(300.));
        assert_eq!(shown_width(Some(300.), Some(3.), None, 720., false), Some(300.));
        assert_eq!(shown_width(Some(300.), Some(0.01), None, 720., false), Some(MIN_WIDTH));
    }

    #[test]
    fn a_picture_in_a_row_fills_its_column() {
        assert_eq!(shown_width(Some(120.), Some(0.25), Some(1600.), 230., true), Some(230.));
        assert_eq!(shown_width(None, None, Some(40.), 230., true), Some(230.));
    }

    #[test]
    fn a_row_of_pictures_is_a_grid_of_pictures_only() {
        let grid = |cols: Vec<Block>| Block::new(BlockKind::Grid, RichText::default()).with_children(cols);
        assert!(picture_row(&grid(vec![col(vec![pic()]), col(vec![pic()])])));
        assert!(picture_row(&grid(vec![col(vec![pic(), pic()]), col(vec![pic()])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()]), col(vec![Block::text("x")])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()]), col(vec![])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()])])));
        assert!(!picture_row(&col(vec![pic()])));
    }
}
