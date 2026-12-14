//! A small, self-contained settings widget: a top tab bar (one tab per page)
//! over a scrollable content area. Deliberately minimal — no search box, no
//! category sidebar — so the consuming app fully controls the contents.
//!
//! Hierarchy:
//!
//! ```ignore
//! Settings              <- tab bar + scrollable body, owns the active-tab state
//!   SettingPage         <- one tab
//!     SettingGroup      <- a titled card of rows
//!       SettingItem     <- label + optional description + a field control
//!         SettingField  <- the control element (switch, dropdown, …)
//! ```
//!
//! All business logic (reading/writing values, instant apply, persistence)
//! lives in the `SettingField` render closures supplied by the caller; this
//! widget only lays them out.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Axis, Bounds, ElementId, Entity, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, canvas, div, fill, point, prelude::FluentBuilder, px, size,
};
use gpui_component::{
    ActiveTheme, StyledExt, h_flex,
    scroll::ScrollableElement,
    tab::{Tab, TabBar},
    v_flex,
};

use crate::cyber;

/// Minimum layout width reserved by [`leader_line`] so label and control never
/// touch even when the leader collapses in a narrow window (matches `gap_3`).
const LEADER_MIN_WIDTH: f32 = 12.;

/// Geometry of a horizontal dashed leader line.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LeaderSpec {
    /// Horizontal breathing room kept empty at each end of the leader box.
    inset: f32,
    /// Width of each dash in logical pixels.
    dash: f32,
    /// Clear space between consecutive dashes in logical pixels.
    gap: f32,
    /// Minimum number of whole dashes required; narrower spans stay blank so a
    /// stray dot never appears beside a wrapped label or wide control.
    min_dashes: usize,
}

impl LeaderSpec {
    const DEFAULT: Self = Self {
        inset: 10.,
        dash: 3.,
        gap: 4.,
        min_dashes: 2,
    };

    fn pitch(self) -> f32 {
        self.dash + self.gap
    }
}

/// Computed grid-aligned dash run inside a leader box.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DashLayout {
    first_x: f32,
    count: usize,
    dash: f32,
    pitch: f32,
}

/// Compute grid-aligned dash positions inside `[origin_x, origin_x + width]`.
///
/// Snapping `first_x` to multiples of `pitch` aligns dashes vertically across
/// stacked rows (like a typeset table of contents) and prevents horizontal
/// swimming while the window resizes. Returns `None` when fewer than
/// `spec.min_dashes` full dashes fit inside the inset span.
fn compute_dash_layout(origin_x: f32, width: f32, spec: LeaderSpec) -> Option<DashLayout> {
    let pitch = spec.pitch();
    if !origin_x.is_finite()
        || !width.is_finite()
        || width <= 0.
        || spec.inset < 0.
        || spec.dash <= 0.
        || pitch <= 0.
        || spec.min_dashes == 0
    {
        return None;
    }
    let span_start = origin_x + spec.inset;
    let span_end = origin_x + width - spec.inset;
    if span_end - span_start < spec.dash {
        return None;
    }
    let first_x = (span_start / pitch).ceil() * pitch;
    if first_x + spec.dash > span_end {
        return None;
    }
    let count = ((span_end - spec.dash - first_x).max(0.) / pitch).floor() as usize + 1;
    if count < spec.min_dashes {
        return None;
    }
    Some(DashLayout {
        first_x,
        count,
        dash: spec.dash,
        pitch,
    })
}

/// Theme-aware leader line color (low-contrast muted ink).
pub fn leader_line_color(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.32)
}

/// Theme-aware faint hover background for a settings row.
///
/// Uses low-alpha `foreground` rather than `muted` or `list_hover` because
/// several bundled themes set `muted` or `list_hover` almost identical to
/// `group_box`, whereas a faint foreground veil gives consistent contrast on
/// every dark, light, Cyberpunk, and cover-tinted surface.
pub fn row_hover_bg(cx: &App) -> Hsla {
    let alpha = if cx.theme().mode.is_dark() {
        0.055
    } else {
        0.045
    };
    cx.theme().foreground.opacity(alpha)
}

/// Corner radius for a settings row hover highlight (`0px` in Cyberpunk themes
/// to match their sharp-cornered HUD chrome, `6px` in stock themes).
pub fn row_radius(cx: &App) -> Pixels {
    if cyber::is_active(cx) { px(0.) } else { px(6.) }
}

/// Reusable dashed horizontal leader line filling the flex gap between a
/// setting label and its control.
///
/// Stretches and shrinks with the row width, reserves at least `12px` of
/// separation when narrow, and paints nothing once fewer than two dashes fit
/// (e.g. when a label wraps or a wide control leaves no gap).
pub fn leader_line(cx: &App) -> AnyElement {
    let color = leader_line_color(cx);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let Some(layout) = compute_dash_layout(
                f32::from(bounds.origin.x),
                f32::from(bounds.size.width),
                LeaderSpec::DEFAULT,
            ) else {
                return;
            };
            let y =
                (f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - 1.) * 0.5).round();
            for i in 0..layout.count {
                let x = layout.first_x + i as f32 * layout.pitch;
                window.paint_quad(fill(
                    Bounds::new(point(px(x), px(y)), size(px(layout.dash), px(1.))),
                    color,
                ));
            }
        },
    )
    .flex_1()
    .min_w(px(LEADER_MIN_WIDTH))
    .h(px(1.))
    .into_any_element()
}

/// Boxed render closure for a [`SettingField`].
type FieldRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// The control element rendered on the right (or below) a setting row.
///
/// The closure is invoked on every render, so it can read live state from the
/// app and wire `on_click` handlers that write back immediately.
#[derive(Clone)]
pub struct SettingField(FieldRenderer);

impl SettingField {
    /// Build a field from a render closure.
    pub fn render<E, R>(render: R) -> Self
    where
        E: IntoElement,
        R: Fn(&mut Window, &mut App) -> E + 'static,
    {
        Self(Rc::new(move |window, cx| {
            render(window, cx).into_any_element()
        }))
    }
}

/// A single setting row.
#[derive(Clone)]
pub struct SettingItem {
    label: SharedString,
    description: Option<SharedString>,
    layout: Axis,
    field: SettingField,
}

impl SettingItem {
    /// Create a row with a label and a field. Defaults to a horizontal layout
    /// (label on the left, field on the right).
    pub fn new(label: impl Into<SharedString>, field: SettingField) -> Self {
        Self {
            label: label.into(),
            description: None,
            layout: Axis::Horizontal,
            field,
        }
    }

    pub fn unlabeled(field: SettingField) -> Self {
        Self {
            label: SharedString::default(),
            description: None,
            layout: Axis::Vertical,
            field,
        }
    }

    /// Add a secondary description under the whole row.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// `Axis::Vertical` stacks the field under the label (used for the folder
    /// list); the default `Axis::Horizontal` puts it on the right.
    pub fn layout(mut self, layout: Axis) -> Self {
        self.layout = layout;
        self
    }

    fn render(&self, row_id: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let horizontal = self.layout == Axis::Horizontal;
        let labeled = !self.label.is_empty();
        let hoverable = horizontal && labeled;
        let hover_bg = row_hover_bg(cx);
        let radius = row_radius(cx);

        let label = div()
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(self.label.clone());
        let description = self.description.clone().map(|desc| {
            div()
                .w_full()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(desc)
        });

        let field = (self.field.0)(window, cx);
        let (head, below) = if horizontal {
            let row = if labeled {
                h_flex()
                    .w_full()
                    .items_center()
                    .child(div().min_w_0().overflow_hidden().child(label))
                    .child(leader_line(cx))
                    .child(div().flex_shrink_0().child(field))
            } else {
                h_flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .child(div().flex_shrink_0().child(field))
            };
            (Some(row.into_any_element()), None)
        } else {
            let above = labeled || description.is_some();
            let field = div().when(above, |this| this.pt_2()).child(field);
            (labeled.then(|| label.into_any_element()), Some(field))
        };

        let content = v_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_1()
            .children(head)
            .children(description)
            .children(below);

        if hoverable {
            content
                .id(("setting-row", row_id))
                .rounded(radius)
                .hover(move |style| style.bg(hover_bg))
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }
}

/// A titled card grouping related rows.
#[derive(Clone, Default)]
pub struct SettingGroup {
    title: Option<SharedString>,
    description: Option<SharedString>,
    items: Vec<SettingItem>,
    anchor: Option<SharedString>,
    separated: bool,
}

impl SettingGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn anchor(mut self, anchor: impl Into<SharedString>) -> Self {
        self.anchor = Some(anchor.into());
        self
    }

    /// Optional heading shown above the card.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }

    pub fn item(mut self, item: SettingItem) -> Self {
        self.items.push(item);
        self
    }

    fn render(
        &self,
        page_ix: usize,
        group_ix: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let cyber_chrome = cyber::chrome(cx);
        let mono_family = cx.theme().mono_font_family.clone();
        let border_color = cx.theme().border;
        let group_box = cx.theme().group_box;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;

        let heading = self.title.clone().map(|title| {
            if let Some(c) = cyber_chrome {
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(3.)).h(px(13.)).bg(c.primary))
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono_family.clone())
                            .font_semibold()
                            .text_color(c.signal)
                            .child("//"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(fg)
                            .child(title.to_uppercase()),
                    )
                    .into_any_element()
            } else {
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(fg)
                    .child(title)
                    .into_any_element()
            }
        });

        let body = v_flex()
            .gap_0p5()
            .p_2()
            .when_some(self.description.clone(), |this, description| {
                this.child(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1p5()
                        .text_sm()
                        .text_color(muted_fg)
                        .child(description),
                )
            })
            .children(self.items.iter().enumerate().map(|(ix, item)| {
                let rule = self.separated && (ix > 0 || self.description.is_some());
                let row_id = (page_ix << 20) | (group_ix << 10) | ix;
                div()
                    .w_full()
                    .when(rule, |this| {
                        this.mt_1p5().pt_2().border_t_1().border_color(border_color)
                    })
                    .child(item.render(row_id, window, cx))
            }));

        let card = if let Some(c) = cyber_chrome {
            div()
                .relative()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            cyber::paint_chamfer(
                                bounds,
                                cyber::ChamferStyle {
                                    cut_tr: 12.,
                                    cut_bl: 0.,
                                    fill: group_box,
                                    border: Some((1., c.border)),
                                },
                                window,
                            );
                            cyber::paint_chamfer_sliver(
                                bounds,
                                12.,
                                2.,
                                2.,
                                c.signal.opacity(0.75),
                                window,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(body.relative())
        } else {
            body.rounded_lg()
                .border_1()
                .border_color(border_color)
                .bg(group_box)
        };

        v_flex()
            .gap_3()
            .children(heading)
            .child(card)
            .into_any_element()
    }
}

/// A single tab's worth of settings.
#[derive(Clone)]
pub struct SettingPage {
    title: SharedString,
    groups: Vec<SettingGroup>,
}

impl SettingPage {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            groups: Vec::new(),
        }
    }

    pub fn group(mut self, group: SettingGroup) -> Self {
        self.groups.push(group);
        self
    }
}

/// Persistent state for the widget: which tab is active and the content scroll
/// position. Held via [`Window::use_keyed_state`] so it survives re-renders.
struct SettingsState {
    active: usize,
    scroll: ScrollHandle,
    request: u64,
}

/// The settings widget. Construct with [`Settings::new`], add [`Settings::pages`],
/// then render it as a child element.
#[derive(IntoElement)]
pub struct Settings {
    id: ElementId,
    pages: Vec<SettingPage>,
    initial_page: usize,
    initial_anchor: Option<SharedString>,
    request: u64,
    on_page_change: Option<PageChangeHandler>,
}

type PageChangeHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

impl Settings {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            pages: Vec::new(),
            initial_page: 0,
            initial_anchor: None,
            request: 0,
            on_page_change: None,
        }
    }

    pub fn initial_page(mut self, page_ix: usize) -> Self {
        self.initial_page = page_ix;
        self
    }

    pub fn initial_anchor(mut self, anchor: Option<SharedString>) -> Self {
        self.initial_anchor = anchor;
        self
    }

    pub fn page_request(mut self, request: u64) -> Self {
        self.request = request;
        self
    }

    pub fn on_page_change(
        mut self,
        handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_page_change = Some(Rc::new(handler));
        self
    }

    pub fn pages(mut self, pages: impl IntoIterator<Item = SettingPage>) -> Self {
        self.pages.extend(pages);
        self
    }
}

impl RenderOnce for Settings {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state: Entity<SettingsState> =
            window.use_keyed_state(self.id.clone(), cx, |_, _| SettingsState {
                active: self.initial_page,
                scroll: ScrollHandle::new(),
                request: self.request.wrapping_sub(1),
            });
        if state.read(cx).request != self.request {
            let anchored = self.initial_anchor.as_ref().and_then(|anchor| {
                self.pages.get(self.initial_page).and_then(|page| {
                    page.groups
                        .iter()
                        .position(|group| group.anchor.as_ref() == Some(anchor))
                })
            });
            state.update(cx, |s, _| {
                s.request = self.request;
                s.active = self.initial_page;
                match anchored {
                    Some(ix) => s.scroll.scroll_to_top_of_item(ix),
                    None => s.scroll.set_offset(point(px(0.), px(0.))),
                }
            });
        }

        // Clamped for this render only. The stored `active` can't actually go out of
        // range today (fixed tab set; clicks always store a valid index), so an
        // out-of-range stored value is tolerated rather than written back.
        let active = state
            .read(cx)
            .active
            .min(self.pages.len().saturating_sub(1));
        let scroll = state.read(cx).scroll.clone();

        let tab_bar = TabBar::new("settings-tabs")
            .underline()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .selected_index(active)
            .children(
                self.pages
                    .iter()
                    .map(|page| Tab::new().label(page.title.clone())),
            )
            .on_click({
                let state = state.clone();
                let on_page_change = self.on_page_change.clone();
                move |index, window, cx| {
                    let i = *index;
                    let changed = state.update(cx, |s, cx| {
                        if s.active == i {
                            return false;
                        }
                        s.active = i;
                        s.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                        true
                    });
                    if changed && let Some(handler) = &on_page_change {
                        handler(index, window, cx);
                    }
                }
            });

        let groups = self
            .pages
            .get(active)
            .map(|page| {
                page.groups
                    .iter()
                    .enumerate()
                    .map(|(group_ix, g)| g.render(active, group_ix, window, cx))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        v_flex()
            .id(self.id.clone())
            .size_full()
            .child(tab_bar)
            .child(
                // `vertical_scrollbar` is only implemented for `Div`, so it goes on
                // this plain (non-stateful) outer container; the inner stateful child
                // owns the scroll position via `track_scroll` against the same handle.
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .id("settings-content")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .p_4()
                            .gap_6()
                            .children(groups),
                    )
                    .vertical_scrollbar(&scroll),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dash_layout_disappears_when_gap_is_too_narrow_or_invalid() {
        let spec = LeaderSpec::DEFAULT;
        assert_eq!(compute_dash_layout(100., 0., spec), None);
        assert_eq!(compute_dash_layout(100., -10., spec), None);
        assert_eq!(compute_dash_layout(100., f32::NAN, spec), None);
        assert_eq!(compute_dash_layout(f32::INFINITY, 200., spec), None);
        // Collapsed to LEADER_MIN_WIDTH: inset leaves no room.
        assert_eq!(compute_dash_layout(100., LEADER_MIN_WIDTH, spec), None);
        // Room for only a single dash inside [110, 120] -> hidden (min_dashes = 2).
        assert_eq!(compute_dash_layout(100., 30., spec), None);
    }

    #[test]
    fn dash_layout_stays_inside_insets_and_meets_minimum_count() {
        let spec = LeaderSpec::DEFAULT;
        let origin_x = 123.4;
        let width = 180.;
        let layout = compute_dash_layout(origin_x, width, spec).expect("wide gap should draw");
        assert!(layout.count >= spec.min_dashes);

        let span_start = origin_x + spec.inset;
        let span_end = origin_x + width - spec.inset;
        let last_end = layout.first_x + (layout.count - 1) as f32 * layout.pitch + layout.dash;
        assert!(layout.first_x >= span_start);
        assert!(last_end <= span_end + 1e-4);
        // Next dash after the last would exceed span_end.
        assert!(last_end + spec.gap + spec.dash > span_end);
        // Previous grid slot before first_x would fall before span_start.
        assert!(layout.first_x - layout.pitch < span_start);
    }

    #[test]
    fn dash_layout_aligns_vertically_across_rows_with_different_label_widths() {
        let spec = LeaderSpec::DEFAULT;
        let pitch = spec.pitch();
        let row_a = compute_dash_layout(112., 300., spec).unwrap();
        let row_b = compute_dash_layout(189., 223., spec).unwrap();
        // Both rows land on exact multiples of pitch so dashes line up in columns.
        assert_eq!(row_a.first_x % pitch, 0.);
        assert_eq!(row_b.first_x % pitch, 0.);
        // Both rows end at the same right edge (412px), so their final dashes align too.
        let end_a = row_a.first_x + (row_a.count - 1) as f32 * pitch;
        let end_b = row_b.first_x + (row_b.count - 1) as f32 * pitch;
        assert_eq!(end_a, end_b);
    }

    #[test]
    fn dash_layout_exact_two_dash_threshold() {
        let spec = LeaderSpec::DEFAULT; // inset=10, dash=3, gap=4, pitch=7, min_dashes=2
        // origin_x = 4 -> span_start = 14 (exact multiple of 7).
        // Two dashes occupy [14..17] and [21..24], so span_end needs >= 24 -> width >= 30.
        assert_eq!(compute_dash_layout(4., 29.9, spec), None);
        let layout = compute_dash_layout(4., 30., spec).unwrap();
        assert_eq!(layout.first_x, 14.);
        assert_eq!(layout.count, 2);
    }
}
