//! Rectangles recorded while a frame is drawn, used for mouse hit-testing.
//!
//! The mouse handler never recomputes a layout: what was drawn last is what
//! can be clicked. Every draw starts with [`HitAreas::clear`], so areas of a
//! section or popup that is no longer visible cannot be hit.

use std::cell::RefCell;

#[cfg(feature = "tui-mouse")]
use ratatui::layout::Position;
use ratatui::layout::Rect;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Header,
    Sidebar,
    SidebarRows,
    Content,
    Traffic,
    TrafficRows,
    Log,
    PopupCancel,
    PopupConfirm,
    OverviewSections,
    LightingGroups,
    LightingAnimations,
    LightingSend,
    /// The row holding both white-light sliders.
    WhiteSliders,
    WhiteWarm,
    WhiteCold,
    WhiteApply,
    WhiteCells,
    OutletRows,
    OutletOn,
    OutletOff,
    AlertActions,
    SystemActions,
    SmoothieRelays,
    SmoothieRelayOn,
    SmoothieRelayOff,
    /// Laser gauge and its buttons.
    SmoothieLaserPanel,
    SmoothieLaser,
    SmoothieApply,
    SmoothieZero,
    ThemeRoles,
    /// A card of the Audio tab, or its line in the narrow layout.
    AudioCard(usize),
    SoundboardSearch,
    SoundboardResults,
    #[cfg(feature = "user")]
    PresenceActions,
    #[cfg(feature = "strichliste")]
    StrichlisteList,
    #[cfg(feature = "config")]
    SettingsRows,
}

#[cfg_attr(not(feature = "tui-mouse"), allow(dead_code))]
#[derive(Copy, Clone)]
struct Area {
    hit: Hit,
    rect: Rect,
    /// Index of the first visible row, for lists and tables.
    first_row: usize,
}

/// Interior mutability lets views that only borrow the app record their areas.
#[derive(Default)]
pub struct HitAreas(RefCell<Vec<Area>>);

impl HitAreas {
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub fn set(&self, hit: Hit, rect: Rect) {
        self.set_rows(hit, rect, 0);
    }

    /// Record the rows of a list or table: `rect` covers only the rows (see
    /// [`list_rows`] and [`table_rows`]) and `first_row` is the scroll offset
    /// the widget rendered with.
    pub fn set_rows(&self, hit: Hit, rect: Rect, first_row: usize) {
        self.0.borrow_mut().push(Area {
            hit,
            rect,
            first_row,
        });
    }
}

#[cfg(feature = "tui-mouse")]
impl HitAreas {
    fn area(&self, hit: Hit) -> Option<Area> {
        self.0
            .borrow()
            .iter()
            .rev()
            .find(|area| area.hit == hit)
            .copied()
    }

    /// The recorded rectangle, or an empty one if it was not drawn.
    pub fn rect(&self, hit: Hit) -> Rect {
        self.area(hit).map(|area| area.rect).unwrap_or_default()
    }

    pub fn contains(&self, hit: Hit, column: u16, row: u16) -> bool {
        self.rect(hit).contains(Position::new(column, row))
    }

    /// Index of the list or table row drawn at this position.
    pub fn row(&self, hit: Hit, column: u16, row: u16) -> Option<usize> {
        let area = self.area(hit)?;
        area.rect
            .contains(Position::new(column, row))
            .then(|| area.first_row + (row - area.rect.y) as usize)
    }
}

/// The rows of a bordered list.
pub fn list_rows(area: Rect) -> Rect {
    Rect::new(
        area.x.saturating_add(1),
        area.y.saturating_add(1),
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    )
}

/// The rows of a bordered table with a one-line header.
pub fn table_rows(area: Rect) -> Rect {
    let inner = list_rows(area);
    Rect::new(
        inner.x,
        inner.y.saturating_add(1),
        inner.width,
        inner.height.saturating_sub(1),
    )
}
