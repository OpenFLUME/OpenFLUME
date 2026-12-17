//! The design-system specimen: a developer page that renders every colour
//! role, type style, spacing step, both control heights, every component in
//! every state, the colour maps and the categorical palette, and a mock of
//! the main window in the IDE layout.  Open it with the hidden palette
//! command "Design system specimen" or `openflume-app --specimen`;
//! `tests/design_system_render.rs` renders it to PNG.
//!
//! Like everything outside `ui::tokens`, it names roles only.

use egui::{Align, Color32, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::components::{
    self as c, ButtonKind, ControlSize, Field, NotificationKind, State, TagKind,
};
use super::icons::Icon;
use super::surface::Level;
use super::tokens::{
    accent, carbon, color, colormap, colormap::ColorMap, font, metrics, radius, size, space, stroke,
};

/// The specimen's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Foundations,
    Controls,
    Patterns,
    Setup,
    Data,
    Frame,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Foundations,
        Page::Controls,
        Page::Patterns,
        Page::Setup,
        Page::Data,
        Page::Frame,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Page::Foundations => "Foundations",
            Page::Controls => "Controls",
            Page::Patterns => "Patterns",
            Page::Setup => "Setup form",
            Page::Data => "Data color",
            Page::Frame => "Window frame",
        }
    }

    /// File-name slug for the renders.
    pub fn slug(self) -> &'static str {
        match self {
            Page::Foundations => "foundations",
            Page::Controls => "controls",
            Page::Patterns => "patterns",
            Page::Setup => "setup",
            Page::Data => "data",
            Page::Frame => "frame",
        }
    }
}

/// The specimen's live demo values.
#[derive(Debug, Clone)]
pub struct SpecimenState {
    pub page: Page,
    text: String,
    check: bool,
    visible: bool,
    quantity: u8,
    mode: u8,
    tab: u8,
    left_tab: u8,
    fluid: u8,
    toggles: [bool; 3],
    momentum_flux: bool,
    kinetic: bool,
    scheme: u8,
}

impl Default for SpecimenState {
    fn default() -> Self {
        SpecimenState {
            page: Page::Foundations,
            text: "Tank".into(),
            check: true,
            visible: true,
            quantity: 0,
            mode: 1,
            tab: 0,
            left_tab: 1,
            fluid: 0,
            toggles: [true, false, true],
            momentum_flux: false,
            kinetic: true,
            scheme: 0,
        }
    }
}

/// The specimen as a closable window over the app.  Returns false once closed.
pub fn window(ctx: &egui::Context, st: &mut SpecimenState) -> bool {
    let mut open = true;
    let screen = ctx.content_rect();
    egui::Window::new("Design system specimen")
        .frame(super::theme::window_frame(ctx))
        .open(&mut open)
        .default_rect(screen.shrink(space::S07))
        .collapsible(false)
        .show(ctx, |ui| {
            egui::ScrollArea::both().show(ui, |ui| page(ui, st));
        });
    open
}

/// The page switcher and the current page.
pub fn page(ui: &mut Ui, st: &mut SpecimenState) {
    egui::Frame::new()
        .fill(color::LAYER_01)
        .inner_margin(egui::Margin::symmetric(space::m(space::S05), 0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(
                    font::HEADING_01
                        .rich("OpenFLUME design system")
                        .color(color::TEXT_PRIMARY),
                );
                ui.add_space(space::S06);
                let opts: Vec<_> = Page::ALL.iter().map(|p| (*p, None, p.as_str())).collect();
                c::tabs(ui, &mut st.page, &opts);
            });
        });
    match st.page {
        Page::Frame => frame_mock(ui, st),
        p => {
            egui::Frame::new()
                .fill(color::BACKGROUND)
                .inner_margin(egui::Margin::same(space::m(space::S06)))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    match p {
                        Page::Foundations => foundations(ui),
                        Page::Controls => controls(ui, st),
                        Page::Patterns => patterns(ui, st),
                        Page::Setup => setup_preview(ui, st),
                        Page::Data => data(ui),
                        Page::Frame => {}
                    }
                });
        }
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(font::HEADING_02.rich(text).color(color::TEXT_PRIMARY));
    ui.add_space(space::S02);
}

fn caption(ui: &mut Ui, text: &str) {
    ui.label(font::LABEL.rich(text).color(color::TEXT_HELPER));
}

// ── Foundations ─────────────────────────────────────────────────────────

/// (role, the iOS colour it is, value)
type Role = (&'static str, &'static str, Color32);

const ROLE_GROUPS: &[(&str, &[Role])] = &[
    (
        "Surfaces",
        &[
            ("background", "systemBackground", color::BACKGROUND),
            ("layer-01", "secondarySystemBackground", color::LAYER_01),
            ("layer-02", "tertiarySystemBackground", color::LAYER_02),
            ("layer-03", "tertiary…Background elevated", color::LAYER_03),
            ("highlight", "accent 70", color::HIGHLIGHT),
        ],
    ),
    (
        "Fills",
        &[
            ("field", "tertiarySystemFill", color::FIELD),
            (
                "button-secondary",
                "secondarySystemFill",
                color::BUTTON_SECONDARY,
            ),
            ("…-hover", "systemFill", color::BUTTON_SECONDARY_HOVER),
            (
                "row / ghost hover",
                "quaternarySystemFill",
                color::LAYER_HOVER_01,
            ),
            ("tag-gray", "systemFill", color::TAG_GRAY_BG),
        ],
    ),
    (
        "Labels",
        &[
            ("text-primary", "label", color::TEXT_PRIMARY),
            ("text-secondary", "secondaryLabel", color::TEXT_SECONDARY),
            ("text-helper", "secondaryLabel", color::TEXT_HELPER),
            ("text-disabled", "tertiaryLabel", color::TEXT_DISABLED),
            (
                "text-placeholder",
                "placeholderText",
                color::TEXT_PLACEHOLDER,
            ),
            ("text-error", "systemRed, accessible", color::TEXT_ERROR),
            ("link-primary", "accent 40", color::LINK_PRIMARY),
            ("text-on-highlight", "accent 20", color::TEXT_ON_HIGHLIGHT),
        ],
    ),
    (
        "Separators and edges",
        &[
            ("border-subtle", "separator", color::BORDER_SUBTLE_01),
            ("checkbox edge", "systemGray", color::BORDER_STRONG_01),
            ("…-hover", "systemGray, accessible", color::BORDER_STRONG_02),
            ("focus", "accent 20", color::FOCUS),
        ],
    ),
    (
        "Interaction",
        &[
            ("interactive", "accent 50", color::INTERACTIVE),
            ("button-primary", "accent 60 (logo)", color::BUTTON_PRIMARY),
            ("…-hover", "accent 60 hover", color::BUTTON_PRIMARY_HOVER),
            ("…-active", "accent 80", color::BUTTON_PRIMARY_ACTIVE),
            (
                "button-danger",
                "systemRed, light acc.",
                color::BUTTON_DANGER,
            ),
            ("selection (canvas)", "accent 40", color::SELECTION),
        ],
    ),
    (
        "Support",
        &[
            ("support-error", "systemRed", color::SUPPORT_ERROR),
            ("support-warning", "systemYellow", color::SUPPORT_WARNING),
            ("support-caution", "systemOrange", color::SUPPORT_CAUTION),
            ("support-success", "systemGreen", color::SUPPORT_SUCCESS),
            ("support-info", "accent 50", color::SUPPORT_INFO),
        ],
    ),
    (
        "Diagram",
        &[
            ("diagram-fluid", "Carbon teal 50", color::DIAGRAM_FLUID),
            (
                "diagram-boundary",
                "Carbon teal 30",
                color::DIAGRAM_BOUNDARY,
            ),
            (
                "diagram-branch",
                "Carbon cool gray 40",
                color::DIAGRAM_BRANCH,
            ),
            ("diagram-solid", "Carbon orange 50", color::DIAGRAM_SOLID),
            (
                "diagram-conductor",
                "Carbon orange 30",
                color::DIAGRAM_CONDUCTOR,
            ),
            ("note-paper", "Carbon warm gray 90", color::NOTE_PAPER),
        ],
    ),
];

fn swatch_row(ui: &mut Ui, (name, ios, c): Role) {
    c::row(ui, size::CONTROL_SM, |ui| {
        let (r, _) =
            ui.allocate_exact_size(vec2(size::CONTROL_XS, size::CONTROL_XS), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, radius::CONTROL, c);
        p.rect_stroke(
            r,
            radius::CONTROL,
            stroke::border(color::BORDER_SUBTLE_01),
            StrokeKind::Inside,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let [_, _, _, a] = c.to_srgba_unmultiplied();
            let value = if a == u8::MAX {
                metrics::hex(c)
            } else {
                format!("{:.0} %", f32::from(a) / 2.55)
            };
            ui.label(
                font::LABEL
                    .rich(format!("{name}  {value}"))
                    .color(color::TEXT_PRIMARY),
            );
            ui.label(font::LABEL.rich(ios).color(color::TEXT_SECONDARY));
        });
    });
}

/// The elevation stack: one tile per level on the content plane, each its
/// level's surface (fill, rim, shadow; the top light comes from
/// `surface::EdgeLight`, as for every surface), with the label roles and
/// a sunken field on it.
fn elevation_stack(ui: &mut Ui) {
    title(ui, "Elevation");
    caption(
        ui,
        "Higher is lighter (iOS dark mode). Raised: a 1 px rim, a lit top edge, a shadow that grows. Sunken fields: an inner top shadow.",
    );
    ui.add_space(space::S03);
    // The column's width (the type samples above may run past it).
    let w = ui
        .max_rect()
        .width()
        .min(ui.clip_rect().right() - ui.max_rect().left() - space::S06);
    let (area, _) = ui.allocate_exact_size(vec2(w, space::S09 * 3.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(area, radius::NONE, color::BACKGROUND);
    let n = Level::ALL.len() as f32;
    let gap = space::S04;
    let tile = vec2((w - gap * (n + 1.0)) / n, area.height() - 2.0 * gap);
    for (i, level) in Level::ALL.into_iter().enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(gap + (tile.x + gap) * i as f32, gap), tile);
        if level != Level::Base {
            p.add(super::surface::frame(level).paint(rect));
        }
        let what = match level {
            Level::Base => "canvas, pages",
            Level::Docked => "tool windows",
            Level::Floating => "canvas controls",
            Level::Modal => "dialogs",
            Level::Popover => "menus, popovers",
            Level::Tooltip => "tooltips",
        };
        let lines: [(&font::TypeStyle, &str, Color32); 4] = [
            (&font::HEADING_01, level.name(), color::TEXT_PRIMARY),
            (&font::LABEL, what, color::TEXT_SECONDARY),
            (&font::LABEL, "disabled", color::TEXT_DISABLED),
            (&font::LABEL, "", color::TEXT_DISABLED),
        ];
        let mut y = rect.top() + space::S03;
        for (s, text, c) in lines {
            p.text(
                pos2(rect.left() + space::S03, y),
                egui::Align2::LEFT_TOP,
                text,
                s.font_id(),
                c,
            );
            y += s.line_height;
        }
        let field = Rect::from_min_size(
            pos2(
                rect.left() + space::S03,
                rect.bottom() - space::S03 - size::CONTROL_XS,
            ),
            vec2(rect.width() - 2.0 * space::S03, size::CONTROL_XS),
        );
        p.rect_filled(field, radius::CONTROL, color::FIELD);
        p.text(
            field.left_center() + vec2(space::S03, 0.0),
            egui::Align2::LEFT_CENTER,
            "225.6",
            font::BODY.font_id(),
            color::TEXT_PRIMARY,
        );
    }
}

fn foundations(ui: &mut Ui) {
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        title(ui, "Color roles");
        caption(
            ui,
            "Apple's dark-mode system colors on Carbon's role names; the logo blue is the accent.",
        );
        ui.add_space(space::S03);
        ui.columns(3, |cc| {
            for (i, (group, roles)) in ROLE_GROUPS.iter().enumerate() {
                let ui = &mut cc[[0, 0, 1, 1, 2, 2, 2][i]];
                ui.push_id(group, |ui| {
                    ui.label(font::HEADING_01.rich(*group).color(color::TEXT_PRIMARY));
                    ui.add_space(space::S02);
                    for r in *roles {
                        swatch_row(ui, *r);
                    }
                    ui.add_space(space::S04);
                });
            }
        });
        let ui = &mut cols[1];
        title(ui, "Type");
        caption(
            ui,
            "The system UI font (SF Pro, Segoe UI, fontconfig; Inter on the web and here), body at 13 px. Nothing below 12 px.",
        );
        ui.add_space(space::S03);
        for s in font::ALL {
            ui.horizontal(|ui| {
                let (r, _) =
                    ui.allocate_exact_size(vec2(size::FORM_LABEL_WIDTH, s.line_height), Sense::hover());
                ui.painter().text(
                    r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    format!("{} {}/{}", s.carbon, s.size, s.line_height),
                    font::MONO_SMALL.font_id(),
                    color::TEXT_HELPER,
                );
                ui.label(
                    s.rich("Tank pressure 225.6 kPa · ṁ 35.4 g/s · ΔP → ρ μ T₂ 10⁻³ ▲ ● ▾")
                        .color(color::TEXT_PRIMARY),
                );
            });
        }
        ui.add_space(space::S03);
        caption(
            ui,
            "Figures are tabular (tnum baked in when the font loads), right-aligned in columns; Mono is for code.",
        );
        ui.horizontal(|ui| {
            for style in [font::BODY, font::LABEL] {
                ui.vertical(|ui| {
                    for v in ["0.001", "101.3", "225.6", "1 000.0", "0 O o 1 l I Ø"] {
                        // right-aligned in a fixed column, as a table cell
                        let g = ui.painter().layout_no_wrap(
                            v.to_owned(),
                            style.font_id(),
                            color::TEXT_PRIMARY,
                        );
                        let (r, _) = ui.allocate_exact_size(
                            vec2(size::FORM_NUMBER_WIDTH, style.line_height),
                            Sense::hover(),
                        );
                        ui.painter().galley(
                            pos2(r.right() - g.size().x, r.center().y - g.size().y / 2.0),
                            g,
                            color::TEXT_PRIMARY,
                        );
                    }
                });
            }
            ui.vertical(|ui| {
                for v in ["225.6 kPa", "239 K", "3.288 kg/m³", "221,800", "—"] {
                    c::value(ui, v, color::TEXT_PRIMARY);
                }
            });
        });
        ui.add_space(space::S05);
        elevation_stack(ui);
        ui.add_space(space::S05);
        title(ui, "Spacing, radius, height, stroke");
        ui.horizontal(|ui| {
            for (n, v) in space::ALL {
                ui.vertical(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(v, space::S03), Sense::hover());
                    ui.painter()
                        .rect_filled(r, radius::NONE, color::INTERACTIVE);
                    caption(ui, &format!("{n} {v}"));
                });
            }
        });
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            for (n, r, h) in [
                ("radius-control 4", radius::CONTROL, size::CONTROL_XS),
                ("radius-surface 6", radius::SURFACE, space::S09),
                ("control-sm 32", radius::CONTROL, size::CONTROL_SM),
                ("control-xs 24", radius::CONTROL, size::CONTROL_XS),
            ] {
                ui.vertical(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(space::S09 * 2.0, space::S09), Sense::hover());
                    let b = Rect::from_min_size(
                        pos2(rect.left(), rect.bottom() - h),
                        vec2(rect.width(), h),
                    );
                    ui.painter().rect_filled(b, r, color::BUTTON_SECONDARY);
                    caption(ui, n);
                });
            }
            for (n, w) in [
                ("border 1", stroke::BORDER),
                ("focus 2", stroke::FOCUS),
                ("bar 3", stroke::NOTIFICATION_BAR),
            ] {
                ui.vertical(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(space::S09, space::S09), Sense::hover());
                    ui.painter().hline(
                        r.x_range(),
                        r.center().y,
                        Stroke::new(w, color::TEXT_SECONDARY),
                    );
                    caption(ui, n);
                });
            }
        });

    });
}

// ── Controls ────────────────────────────────────────────────────────────

const STATES: [State; 6] = [
    State::Rest,
    State::Hover,
    State::Active,
    State::Focus,
    State::Selected,
    State::Disabled,
];

fn state_header(ui: &mut Ui, first: f32, cell: f32, states: &[State]) {
    ui.horizontal(|ui| {
        ui.allocate_exact_size(vec2(first, size::CONTROL_XS), Sense::hover());
        for s in states {
            let (r, _) = ui.allocate_exact_size(vec2(cell, size::CONTROL_XS), Sense::hover());
            ui.painter().text(
                r.left_center(),
                egui::Align2::LEFT_CENTER,
                s.as_str(),
                font::LABEL.font_id(),
                color::TEXT_HELPER,
            );
        }
    });
}

/// A fixed-size cell of a state grid, its content left-aligned and centred.
fn cell_at(ui: &mut Ui, w: f32, h: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(vec2(w, h));
        add(ui);
    });
}

fn row_label(ui: &mut Ui, w: f32, h: f32, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().text(
        r.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        font::LABEL.font_id(),
        color::TEXT_SECONDARY,
    );
}

fn controls(ui: &mut Ui, st: &mut SpecimenState) {
    let first = space::S09 * 3.0;
    let cell = space::S09 * 3.0;
    title(ui, "Buttons");
    caption(
        ui,
        "Primary: the one main action. Secondary: its alternatives. Ghost: toolbars, rows, inline. Danger: destructive.",
    );
    state_header(ui, first, cell, &STATES);
    for (sz, sn) in [(ControlSize::Sm, "sm 32"), (ControlSize::Xs, "xs 24")] {
        for (kind, kn) in [
            (ButtonKind::Primary, "primary"),
            (ButtonKind::Secondary, "secondary"),
            (ButtonKind::Ghost, "ghost"),
            (ButtonKind::Danger, "danger"),
            (ButtonKind::DangerGhost, "danger ghost"),
        ] {
            ui.horizontal(|ui| {
                row_label(ui, first, sz.height(), &format!("{kn} · {sn}"));
                for s in STATES {
                    let label = if kind == ButtonKind::Primary {
                        "Run"
                    } else if matches!(kind, ButtonKind::Danger | ButtonKind::DangerGhost) {
                        "Discard"
                    } else {
                        "Export"
                    };
                    let icon = (kind == ButtonKind::Primary).then_some(Icon::Play);
                    cell_at(ui, cell, sz.height(), |ui| {
                        c::button_preview(ui, kind, sz, icon, label, s);
                    });
                }
            });
        }
    }
    ui.add_space(space::S05);
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        title(ui, "Icon buttons");
        let cellw = space::S09;
        state_header(ui, space::S09 * 2.0, cellw, &STATES);
        for (sz, sn) in [(ControlSize::Sm, "sm 32"), (ControlSize::Xs, "xs 24")] {
            ui.horizontal(|ui| {
                row_label(ui, space::S09 * 2.0, sz.height(), sn);
                for s in STATES {
                    cell_at(ui, cellw, sz.height(), |ui| {
                        c::icon_button_preview(ui, sz, Icon::Fit, s);
                    });
                }
            });
        }
        ui.add_space(space::S05);
        title(ui, "Checkbox and eye toggle");
        caption(
            ui,
            "Checkbox: a setting that changes the model or result. Eye: show / hide only.",
        );
        let states = [
            State::Rest,
            State::Hover,
            State::Focus,
            State::Disabled,
            State::Error,
        ];
        let cw = space::S09 * 2.0 + space::S06;
        state_header(ui, space::S09 * 2.0, cw, &states);
        for (on, n) in [(false, "unchecked"), (true, "checked")] {
            ui.horizontal(|ui| {
                row_label(ui, space::S09 * 2.0, size::CONTROL_XS, n);
                for s in states {
                    cell_at(ui, cw, size::CONTROL_XS, |ui| {
                        c::checkbox_preview(ui, on, "Entrapped gas", s);
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            row_label(ui, space::S09 * 2.0, size::CONTROL_XS, "live");
            c::checkbox(ui, &mut st.check, "Heat loss");
            ui.add_space(space::S05);
            c::eye_toggle(ui, &mut st.visible, "Tank pressure");
            caption(
                ui,
                if st.visible {
                    "series shown"
                } else {
                    "series hidden"
                },
            );
        });
        ui.add_space(space::S05);
        title(ui, "Toggles in the app today (ui::icons)");
        caption(
            ui,
            "Pressed when on (highlight fill); View options' eye rows.",
        );
        ui.horizontal(|ui| {
            for (i, (icon, tip)) in [
                (Icon::Grid, "Grid (G)"),
                (Icon::Map, "Minimap"),
                (Icon::Text, "Labels"),
            ]
            .into_iter()
            .enumerate()
            {
                if super::icons::icon_toggle(ui, icon, st.toggles[i], tip).clicked() {
                    st.toggles[i] = !st.toggles[i];
                }
            }
            ui.add_space(space::S05);
            for (i, l) in [(0, "Fluid nodes"), (1, "Thermal network")] {
                if super::icons::eye_toggle(ui, st.toggles[i], l).clicked() {
                    st.toggles[i] = !st.toggles[i];
                }
            }
            caption(
                ui,
                if st.visible {
                    "series shown"
                } else {
                    "series hidden"
                },
            );
        });

        let ui = &mut cols[1];
        title(ui, "Fields");
        caption(
            ui,
            "Sunken fill (no edge at rest; the edge is for focus and errors), unit inside, helper or error below.",
        );
        let fw = space::S09 * 4.0;
        let cases = [
            ("default", State::Rest),
            ("hover", State::Hover),
            ("focus", State::Focus),
            ("error", State::Error),
            ("disabled", State::Disabled),
        ];
        for chunk in cases.chunks(3) {
            ui.horizontal_top(|ui| {
                for (n, s) in chunk {
                    ui.push_id(n, |ui| {
                        let label = format!("Pressure ({n})");
                        let mut v = "500000".to_owned();
                        let mut f = Field::new(&label).unit("Pa").width(fw).preview(*s);
                        f = match s {
                            State::Error => f.error(Some("Must be positive")),
                            State::Disabled => f.helper("No effect: boundary node"),
                            _ => f.helper("Initial absolute pressure"),
                        };
                        ui.vertical(|ui| {
                            ui.set_width(fw);
                            f.show(ui, &mut v);
                        });
                    });
                }
                if chunk.len() < 3 {
                    ui.push_id("live-field", |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(fw);
                            Field::new("Label (live)")
                                .width(fw)
                                .placeholder("Name")
                                .helper("Type here")
                                .show(ui, &mut st.text);
                        });
                    });
                }
            });
            ui.add_space(space::S03);
        }
    });
}

// ── Patterns ────────────────────────────────────────────────────────────

fn patterns(ui: &mut Ui, st: &mut SpecimenState) {
    ui.columns(3, |cols| {
        let ui = &mut cols[0];
        title(ui, "Select");
        ui.horizontal(|ui| {
            c::select(
                ui,
                "fluid",
                space::S09 * 3.0,
                &mut st.fluid,
                &[(0, "Air"), (1, "Nitrogen"), (2, "Hydrogen (para)")],
            );
            c::select(
                ui,
                "more",
                space::S09 + space::S05,
                &mut st.quantity,
                &[(0, "More"), (1, "Density"), (2, "Enthalpy")],
            );
        });
        caption(
            ui,
            "The selected text truncates, never clips; the caret is the icon font's.",
        );
        ui.add_space(space::S05);
        title(ui, "Segmented chips");
        caption(ui, "One choice among views of the same content.");
        ui.push_id("seg-q", |ui| {
            c::segmented(
                ui,
                &mut st.quantity,
                &[
                    (0, "Pressure"),
                    (1, "Temperature"),
                    (2, "Mass flow"),
                    (3, "ΔP"),
                ],
            );
        });
        ui.add_space(space::S03);
        ui.push_id("seg-m", |ui| {
            c::segmented(ui, &mut st.mode, &[(0, "Steady"), (1, "Transient")]);
        });
        ui.add_space(space::S05);
        title(ui, "Tabs");
        caption(
            ui,
            "Switch documents or pages; the selected tab joins the content below.",
        );
        egui::Frame::new().fill(color::LAYER_01).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                c::tabs(
                    ui,
                    &mut st.tab,
                    &[
                        (0, Some(Icon::Tree), "Model"),
                        (1, Some(Icon::Sliders), "Setup"),
                        (2, Some(Icon::ChartBars), "Sweep"),
                        (3, Some(Icon::Chart), "Results"),
                    ],
                );
            });
        });
        ui.add_space(space::S05);
        title(ui, "Tags");
        ui.horizontal(|ui| {
            c::tag(ui, TagKind::Gray, "transient");
            c::tag(ui, TagKind::Accent, "auto");
            c::tag(ui, TagKind::Green, "converged");
            c::tag(ui, TagKind::Red, "2 errors");
        });
        ui.add_space(space::S05);
        title(ui, "Empty state");
        egui::Frame::new()
            .fill(color::LAYER_01)
            .corner_radius(radius::SURFACE)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                c::empty_state(
                    ui,
                    Icon::Chart,
                    "No results yet",
                    "Run the model to see pressures and flows.",
                    Some("Run"),
                );
                ui.add_space(space::S05);
            });

        let ui = &mut cols[1];
        title(ui, "Inline notifications");
        for (k, t, b, a) in [
            (
                NotificationKind::Error,
                "Run failed",
                Some("Node Tank has no fluid."),
                Some("Show"),
            ),
            (
                NotificationKind::Warning,
                "Results are stale",
                Some("The model changed."),
                Some("Rerun"),
            ),
            (
                NotificationKind::Success,
                "Converged",
                Some("501 steps, 0.8 s."),
                None,
            ),
            (
                NotificationKind::Info,
                "Initial values",
                Some("Colors show the inputs."),
                None,
            ),
        ] {
            ui.push_id(t, |ui| {
                c::inline_notification(ui, k, t, b, a);
            });
            ui.add_space(space::S03);
        }
        ui.add_space(space::S03);
        title(ui, "Tooltip and menu");
        ui.horizontal_top(|ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.label("Fit the view to the model (F)");
            });
            ui.add_space(space::S05);
            ui.vertical(|ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(space::S09 * 4.0);
                    ui.style_mut().visuals.button_frame = false;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let _ = ui.button(Icon::Copy.with("Duplicate"));
                    let _ = ui.button(Icon::Rename.with("Rename"));
                    ui.separator();
                    let _ = ui.add(egui::Button::new(
                        RichText::new(Icon::Delete.with("Delete")).color(color::TEXT_ERROR),
                    ));
                })
            });
        });
        ui.add_space(space::S05);
        title(ui, "No effect in the current configuration");
        caption(ui, "Shown, disabled, and says why; never hidden.");
        c::no_effect(
            ui,
            "Mode is Steady; time step applies to transient runs",
            |ui| {
                let mut v = "0.01".to_owned();
                Field::new("Time step")
                    .unit("s")
                    .width(space::S09 * 4.0)
                    .show(ui, &mut v);
            },
        );

        let ui = &mut cols[2];
        title(ui, "Tool window, tree rows, inspector");
        egui::Frame::new()
            .fill(color::LAYER_01)
            .corner_radius(radius::SURFACE)
            .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
            .show(ui, |ui| {
                c::tool_window_header(ui, "Outline", |ui| {
                    c::icon_button(ui, ControlSize::Xs, Icon::Filter, "Filter");
                    c::icon_button(ui, ControlSize::Xs, Icon::Add, "Add");
                });
                for (i, (d, ic, l, det, sel)) in [
                    (0, Some(Icon::Drop), "Fluid nodes", Some("2"), false),
                    (1, None, "Tank", Some("internal"), true),
                    (1, None, "Ambient", Some("boundary"), false),
                    (0, Some(Icon::Pipe), "Branches", Some("1"), false),
                    (1, None, "Orifice", Some("orifice"), false),
                ]
                .into_iter()
                .enumerate()
                {
                    c::list_row(ui, ui.scope_id().with(("tree", i)), d, ic, l, det, sel);
                }
            });
        ui.add_space(space::S05);
        egui::Frame::new()
            .fill(color::LAYER_01)
            .corner_radius(radius::SURFACE)
            .inner_margin(egui::Margin::symmetric(
                space::m(space::S03),
                space::m(space::S02),
            ))
            .show(ui, |ui| {
                c::section_header_with(ui, "Conditions", |ui| {
                    c::icon_button(ui, ControlSize::Xs, Icon::More, "More condition actions");
                });
                let lw = space::S09 * 2.0;
                for (l, v, u) in [
                    ("Pressure", "500000", "Pa"),
                    ("Temperature", "300", "K"),
                    ("Volume", "0.1", "m³"),
                ] {
                    ui.push_id(l, |ui| {
                        c::property_row(ui, l, lw, |ui| {
                            let mut s = v.to_owned();
                            Field::bare().unit(u).show(ui, &mut s);
                        });
                    });
                    ui.add_space(space::S02);
                }
                c::property_row(ui, "Type", lw, |ui| {
                    let w = ui.available_width();
                    c::select(
                        ui,
                        "node-type",
                        w,
                        &mut st.mode,
                        &[(0, "Boundary"), (1, "Internal")],
                    );
                });
                ui.add_space(space::S02);
                c::property_row(ui, "Heat loss", lw, |ui| {
                    c::checkbox(ui, &mut st.check, "Enabled");
                });
            });
    });
}

// ── Setup form (ui::form on the tokens) ────────────────────────────────

/// The Physics page laid out with `ui::form`, as a preview of the Setup
/// migration (the real page is not migrated here).
fn setup_preview(ui: &mut Ui, st: &mut SpecimenState) {
    use super::form::{self, Number, Row, Tone};
    use egui::Id;
    ui.set_max_width(super::theme::FORM_MAX_WIDTH);
    ui.label(font::HEADING_03.rich("Physics").color(color::TEXT_PRIMARY));
    form::summary(
        ui,
        if st.momentum_flux {
            "Quasi-1-D compressible: momentum flux + kinetic energy"
        } else {
            "Algebraic momentum + static enthalpy (default)"
        },
        "Fast and stable for liquids and low-Mach gas flow; add momentum flux for high-speed gas.",
    );
    form::section(
        ui,
        "Momentum and energy",
        Some("How each branch treats inertia and kinetic energy."),
        |ui| {
            if let Some(v) = Row::new("Momentum flux")
                .help("Adds the ρu² term along each branch: needed above about Mach 0.3.")
                .checkbox(ui, "Include momentum flux", st.momentum_flux)
            {
                st.momentum_flux = v;
            }
            if let Some(v) = Row::new("Kinetic energy")
                .help("Total rather than static enthalpy at the nodes.")
                .checkbox(ui, "Include kinetic energy", st.kinetic)
            {
                st.kinetic = v;
            }
            let reason = (!st.momentum_flux).then_some("momentum flux is off");
            if let Some(v) = Row::new("Flux scheme")
                .help("Upwind is stable; central is second order but can oscillate.")
                .no_effect(reason)
                .select(
                    ui,
                    Id::unique("spec-scheme"),
                    &st.scheme,
                    &[(0, "Upwind"), (1, "Central")],
                )
            {
                st.scheme = v;
            }
        },
    );
    form::section(ui, "Gravity", None, |ui| {
        let _ = Row::new("Gravitational acceleration")
            .unit("m/s²")
            .help("Static head from the nodes' elevation (z).")
            .number(
                ui,
                Id::unique("spec-gravity"),
                Number::plain(Some(9.80665), "9.80665").check(form::positive),
            );
    });
    form::advanced(
        ui,
        "spec-closures",
        "Closure constants",
        "All published values",
        true,
        |ui| {
            form::subheading(
                ui,
                "Dittus–Boelter",
                Some("Nu = C · Re^m · Pr^n, single-phase convection"),
            );
            for (k, (l, v)) in [
                ("Leading coefficient C", 0.023),
                ("Reynolds exponent m", 0.8),
                ("Prandtl exponent n", 0.4),
            ]
            .into_iter()
            .enumerate()
            {
                let _ = Row::new(l).number(
                    ui,
                    Id::unique(("spec-dittus", k)),
                    Number::plain(None, &format!("{v}")),
                );
            }
        },
    );
    form::callout(ui, Tone::Suggest, |ui| {
        ui.label(super::theme::form_callout_title("Suggested for this model"));
        form::wrapped(
            ui,
            super::theme::form_help("The tank vents gas near sonic speed: include momentum flux."),
        );
    });
}

// ── Data colour ─────────────────────────────────────────────────────────

fn ramp(ui: &mut Ui, map: ColorMap, name: &str, lo: &str, hi: &str) {
    ui.label(font::HEADING_01.rich(name).color(color::TEXT_PRIMARY));
    let w = ui.available_width().min(space::S09 * 12.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, space::S07 + space::S05), Sense::hover());
    let bar = Rect::from_min_size(r.min, vec2(w, space::S06));
    let p = ui.painter();
    let n = 128;
    for i in 0..n {
        let t0 = i as f32 / n as f32;
        let seg = Rect::from_min_max(
            pos2(bar.left() + bar.width() * t0, bar.top()),
            pos2(
                bar.left() + bar.width() * (i + 1) as f32 / n as f32 + stroke::BORDER,
                bar.bottom(),
            ),
        );
        p.rect_filled(seg, radius::NONE, colormap::sample(map, f64::from(t0)));
    }
    for k in 0..=4 {
        let t = k as f32 / 4.0;
        let x = bar.left() + bar.width() * t;
        p.vline(
            x,
            bar.bottom()..=bar.bottom() + space::S02,
            stroke::border(color::TEXT_HELPER),
        );
        let label = match k {
            0 => format!("{lo}  t=0"),
            4 => format!("t=1  {hi}"),
            _ => format!("{t:.2}"),
        };
        let align = match k {
            0 => egui::Align2::LEFT_TOP,
            4 => egui::Align2::RIGHT_TOP,
            _ => egui::Align2::CENTER_TOP,
        };
        p.text(
            pos2(x, bar.bottom() + space::S02),
            align,
            label,
            font::MONO_SMALL.font_id(),
            color::TEXT_HELPER,
        );
    }
    ui.add_space(space::S03);
}

fn data(ui: &mut Ui) {
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        title(ui, "Color maps (per quantity)");
        caption(ui, "Out-of-range values keep the end colors. Images under CVD simulation: docs/dev/design-system/.");
        ui.add_space(space::S03);
        ramp(ui, ColorMap::Magnitude, "Magnitude: pressure, mass flow, ΔP (viridis 0.15–1)", "low", "high");
        ramp(ui, ColorMap::Temperature, "Temperature: diverging cold → warm (Moreland cool-warm)", "cold", "warm");
        ramp(ui, ColorMap::Quality, "Quality 0–1 (magma 0.25–0.98)", "liquid", "vapor");
        ui.add_space(space::S05);
        title(ui, "Categorical series (Carbon dark, in order)");
        for (row, chunk) in colormap::CATEGORICAL.chunks(7).enumerate() {
            ui.horizontal(|ui| {
                for (k, (n, c)) in chunk.iter().enumerate() {
                    ui.vertical(|ui| {
                        let w = space::S09 + space::S06 + space::S04;
                        let (r, _) = ui.allocate_exact_size(vec2(w, space::S06), Sense::hover());
                        ui.painter().rect_filled(r, radius::CONTROL, *c);
                        let label = format!("{} {n}", row * 7 + k + 1);
                        ui.label(font::LABEL.rich(label).color(color::TEXT_SECONDARY));
                    });
                }
            });
        }
        ui.add_space(space::S03);
        let w = ui.available_width().min(space::S09 * 12.0);
        let (r, _) = ui.allocate_exact_size(vec2(w, space::S09 * 3.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, radius::SURFACE, color::LAYER_01);
        for i in 0..8 {
            let pts: Vec<_> = (0..=40)
                .map(|k| {
                    let x = k as f32 / 40.0;
                    let y = 0.15 + 0.7 * ((x * (2.0 + i as f32 * 0.4) + i as f32).sin() * 0.25 + 0.5 - i as f32 * 0.03);
                    pos2(r.left() + space::S03 + x * (r.width() - space::S05), r.top() + y * r.height())
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(stroke::FOCUS, colormap::series(i))));
        }

        let ui = &mut cols[1];
        title(ui, "Accent scale (OKLCH, logo = 60)");
        caption(ui, "Contrast on background / layer-01 / layer-02 / layer-03, and of white text on the step.");
        for (n, c) in accent::SCALE {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(space::S09 * 2.0, size::CONTROL_XS), Sense::hover());
                ui.painter().rect_filled(r, radius::CONTROL, c);
                ui.label(font::MONO_SMALL.rich(format!(
                    "{n:>3} {}  {:>5.2} {:>5.2} {:>5.2} {:>5.2}  white {:>5.2}",
                    metrics::hex(c),
                    metrics::contrast(c, color::BACKGROUND),
                    metrics::contrast(c, color::LAYER_01),
                    metrics::contrast(c, color::LAYER_02),
                    metrics::contrast(c, color::LAYER_03),
                    metrics::contrast(carbon::WHITE, c),
                )).color(color::TEXT_SECONDARY));
            });
        }
        ui.add_space(space::S05);
        title(ui, "Label roles on every surface level");
        for (n, fg) in [
            ("label", color::TEXT_PRIMARY),
            ("secondaryLabel", color::TEXT_SECONDARY),
            ("tertiaryLabel", color::TEXT_DISABLED),
            ("text-error", color::TEXT_ERROR),
            ("link-primary", color::LINK_PRIMARY),
        ] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (_, bg) in color::SURFACES {
                    let (r, _) = ui.allocate_exact_size(vec2(space::S09 * 2.5, size::CONTROL_XS), Sense::hover());
                    ui.painter().rect_filled(r, radius::NONE, bg);
                    ui.painter().text(
                        r.left_center() + vec2(space::S03, 0.0),
                        egui::Align2::LEFT_CENTER,
                        format!("{n} {:.1}", metrics::contrast(fg, bg)),
                        font::LABEL.font_id(),
                        fg,
                    );
                }
            });
        }
    });
}

// ── Window frame (IDE layout mock) ──────────────────────────────────────

/// Depth, icon, label, detail, selected.
type TreeRow = (
    usize,
    Option<Icon>,
    &'static str,
    Option<&'static str>,
    bool,
);

fn bar(ui: &mut Ui, fill: Color32, h: f32, add: impl FnOnce(&mut Ui)) -> Rect {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
        .show(ui, |ui| {
            c::row(ui, h, |ui| {
                ui.spacing_mut().item_spacing.x = space::S02;
                add(ui);
            });
        })
        .response
        .rect
}

fn hairline(ui: &Ui, a: egui::Pos2, b: egui::Pos2) {
    ui.painter()
        .line_segment([a, b], stroke::border(color::BORDER_SUBTLE_00));
}

fn frame_mock(ui: &mut Ui, st: &mut SpecimenState) {
    let full = ui.available_rect_before_wrap();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // Toolbar.
    let toolbar = bar(ui, color::LAYER_01, size::CONTROL_SM, |ui| {
        ui.label(
            font::HEADING_01
                .rich("OpenFLUME")
                .color(color::LINK_PRIMARY),
        );
        ui.add_space(space::S03);
        ui.label(
            font::BODY
                .rich("tank-blowdown.fn")
                .color(color::TEXT_SECONDARY),
        );
        ui.add_space(space::S05);
        for (i, t) in [
            (Icon::New, "New"),
            (Icon::Open, "Open"),
            (Icon::Save, "Save"),
            (Icon::Undo, "Undo"),
            (Icon::Redo, "Redo"),
        ] {
            c::icon_button(ui, ControlSize::Xs, i, t);
        }
        ui.add_space(space::S03);
        c::button(
            ui,
            ButtonKind::Ghost,
            ControlSize::Xs,
            Some(Icon::Examples),
            "Examples",
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            c::icon_button(ui, ControlSize::Xs, Icon::Commands, "Commands (Ctrl/Cmd+K)");
            c::icon_button(ui, ControlSize::Xs, Icon::Docs, "Docs");
            ui.add_space(space::S03);
            c::button(
                ui,
                ButtonKind::Primary,
                ControlSize::Xs,
                Some(Icon::Play),
                "Run",
            );
        });
    });
    let top = toolbar.bottom();
    hairline(ui, pos2(full.left(), top), pos2(full.right(), top));
    let status_h = size::CONTROL_XS;
    let body = Rect::from_min_max(
        pos2(full.left(), top),
        pos2(full.right(), full.bottom() - status_h),
    );
    let left_w = space::S09 * 5.0 + space::S05;
    let right_w = space::S09 * 6.0 + space::S06;
    let left = Rect::from_min_max(body.min, pos2(body.left() + left_w, body.bottom()));
    let right = Rect::from_min_max(pos2(body.right() - right_w, body.top()), body.max);
    let centre = Rect::from_min_max(
        pos2(left.right(), body.top()),
        pos2(right.left(), body.bottom()),
    );

    // Left tool window.
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(left).id_salt("mock-left"),
        |ui| {
            ui.painter()
                .rect_filled(left, radius::NONE, color::LAYER_01);
            ui.spacing_mut().item_spacing = vec2(space::S02, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
                .show(ui, |ui| {
                    c::row(ui, size::CONTROL_SM, |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        c::segmented(ui, &mut st.left_tab, &[(0, "Parts"), (1, "Outline")]);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            c::icon_button(ui, ControlSize::Xs, Icon::Sidebar, "Hide panel");
                        });
                    });
                    let mut q = String::new();
                    Field::bare()
                        .placeholder("Filter the outline")
                        .show(ui, &mut q);
                    ui.add_space(space::S02);
                    let rows: [TreeRow; 12] = [
                        (0, Some(Icon::Settings), "Setup", Some("4"), false),
                        (1, None, "Solver", Some("transient · 5 s"), false),
                        (1, None, "Fluids", Some("air"), false),
                        (0, Some(Icon::Drop), "Fluid nodes", Some("2"), false),
                        (1, None, "Tank", Some("internal"), true),
                        (1, None, "Ambient", Some("boundary"), false),
                        (0, Some(Icon::Pipe), "Branches", Some("1"), false),
                        (1, None, "Orifice", Some("orifice"), false),
                        (0, Some(Icon::Thermometer), "Solid nodes", Some("0"), false),
                        (0, Some(Icon::Note), "Notes", Some("1"), false),
                        (0, Some(Icon::Chart), "Results", Some("1"), false),
                        (1, None, "Run 1 · Base", Some("converged"), false),
                    ];
                    for (i, (d, ic, l, det, sel)) in rows.into_iter().enumerate() {
                        c::list_row(ui, ui.scope_id().with(("mock-tree", i)), d, ic, l, det, sel);
                    }
                });
        },
    );
    hairline(
        ui,
        pos2(left.right(), left.top()),
        pos2(left.right(), left.bottom()),
    );

    // Centre: editor tabs, canvas header, canvas, results dock.
    let dock_h = space::S09 * 5.0 + space::S06;
    let canvas_area =
        Rect::from_min_max(centre.min, pos2(centre.right(), centre.bottom() - dock_h));
    let dock = Rect::from_min_max(pos2(centre.left(), canvas_area.bottom()), centre.max);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(canvas_area)
            .id_salt("mock-centre"),
        |ui| {
            ui.painter()
                .rect_filled(canvas_area, radius::NONE, color::BACKGROUND);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let tabs_rect = ui.available_rect_before_wrap();
            ui.painter().rect_filled(
                Rect::from_min_size(tabs_rect.min, vec2(tabs_rect.width(), size::CONTROL_SM)),
                radius::NONE,
                color::LAYER_01,
            );
            ui.horizontal(|ui| {
                c::tabs(
                    ui,
                    &mut st.tab,
                    &[
                        (0, Some(Icon::Tree), "Model"),
                        (1, Some(Icon::Sliders), "Setup"),
                        (2, Some(Icon::ChartBars), "Sweep"),
                        (3, Some(Icon::Chart), "Results"),
                    ],
                );
            });
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
                .show(ui, |ui| {
                    c::row(ui, size::CONTROL_SM, |ui| {
                        ui.spacing_mut().item_spacing.x = space::S03;
                        ui.label(font::LABEL.rich("Fluid").color(color::TEXT_HELPER));
                        c::select(
                            ui,
                            "mock-fluid",
                            space::S09 + space::S06,
                            &mut st.fluid,
                            &[(0, "Air"), (1, "N₂"), (2, "H₂")],
                        );
                        ui.label(font::LABEL.rich("Mode").color(color::TEXT_HELPER));
                        c::select(
                            ui,
                            "mock-mode",
                            space::S09 * 2.0,
                            &mut st.mode,
                            &[(0, "Steady"), (1, "Transient")],
                        );
                        c::tag(ui, TagKind::Green, "Ready · Run");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(font::LABEL.rich("225.6 kPa").color(color::TEXT_SECONDARY));
                            let (r, _) = ui.allocate_exact_size(
                                vec2(space::S09 * 2.0, space::S03),
                                Sense::hover(),
                            );
                            for k in 0..64 {
                                let t = k as f32 / 64.0;
                                let seg = Rect::from_min_max(
                                    pos2(r.left() + r.width() * t, r.top()),
                                    pos2(
                                        r.left()
                                            + r.width() * (k + 1) as f32 / 64.0
                                            + stroke::BORDER,
                                        r.bottom(),
                                    ),
                                );
                                ui.painter().rect_filled(
                                    seg,
                                    radius::NONE,
                                    colormap::sample(ColorMap::Magnitude, f64::from(t)),
                                );
                            }
                            ui.label(font::LABEL.rich("101.3").color(color::TEXT_SECONDARY));
                            ui.push_id("mock-q", |ui| {
                                c::segmented(
                                    ui,
                                    &mut st.quantity,
                                    &[(0, "P"), (1, "T"), (2, "ṁ"), (3, "ΔP")],
                                );
                            });
                        });
                    });
                });
            let canvas = ui.available_rect_before_wrap();
            let p = ui.painter();
            let step = space::S06;
            let mut x = canvas.left();
            while x < canvas.right() {
                p.vline(
                    x,
                    canvas.y_range(),
                    stroke::border(color::DIAGRAM_GRID_MINOR),
                );
                x += step;
            }
            let mut y = canvas.top();
            while y < canvas.bottom() {
                p.hline(
                    canvas.x_range(),
                    y,
                    stroke::border(color::DIAGRAM_GRID_MINOR),
                );
                y += step;
            }
            let a = canvas.center() + vec2(-space::S09 * 4.0, 0.0);
            let o = canvas.center();
            let b = canvas.center() + vec2(space::S09 * 4.0, 0.0);
            p.line_segment([a, b], Stroke::new(stroke::FOCUS, color::DIAGRAM_BRANCH));
            p.circle_filled(a, space::S04, colormap::sample(ColorMap::Magnitude, 1.0));
            p.circle_stroke(a, space::S04 + space::S01, stroke::focus(color::SELECTION));
            p.rect_filled(
                Rect::from_center_size(o, vec2(space::S03, space::S05)),
                radius::NONE,
                color::DIAGRAM_BRANCH,
            );
            p.rect_filled(
                Rect::from_center_size(b, egui::Vec2::splat(space::S06)),
                radius::CONTROL,
                colormap::sample(ColorMap::Magnitude, 0.0),
            );
            for (pt, l, v) in [
                (a, "Tank", "225.6 kPa · 239 K"),
                (b, "Ambient", "101.3 kPa · 300 K"),
                (o, "Orifice", "35.38 g/s"),
            ] {
                p.text(
                    pt + vec2(0.0, space::S05),
                    egui::Align2::CENTER_TOP,
                    l,
                    font::LABEL.font_id(),
                    color::TEXT_PRIMARY,
                );
                p.text(
                    pt + vec2(0.0, space::S05 + font::LABEL.line_height),
                    egui::Align2::CENTER_TOP,
                    v,
                    font::LABEL.font_id(),
                    color::TEXT_HELPER,
                );
            }
        },
    );
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(dock).id_salt("mock-dock"),
        |ui| {
            ui.painter()
                .rect_filled(dock, radius::NONE, color::LAYER_01);
            hairline(ui, dock.left_top(), dock.right_top());
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
                .show(ui, |ui| {
                    c::tool_window_header(ui, "Results", |ui| {
                        c::icon_button(ui, ControlSize::Xs, Icon::CaretDown, "Collapse");
                        c::icon_button(
                            ui,
                            ControlSize::Xs,
                            Icon::OpenTab,
                            "Open in the Results tab",
                        );
                        c::icon_button(ui, ControlSize::Xs, Icon::StepForward, "Step forward");
                        c::icon_button(ui, ControlSize::Xs, Icon::Play, "Play");
                        ui.label(
                            font::LABEL
                                .rich("t = 5.0 / 5 s")
                                .color(color::TEXT_SECONDARY),
                        );
                    });
                    c::row(ui, size::CONTROL_XS, |ui| {
                        ui.spacing_mut().item_spacing.x = space::S03;
                        ui.push_id("mock-views", |ui| {
                            let mut v = 0u8;
                            c::segmented(
                                ui,
                                &mut v,
                                &[
                                    (0, "Pressure"),
                                    (1, "Temperature"),
                                    (2, "Mass flow"),
                                    (3, "Profile"),
                                ],
                            );
                        });
                        c::tag(ui, TagKind::Accent, "auto");
                        for (i, n) in ["Tank", "Ambient (boundary)"].iter().enumerate() {
                            let (r, _) = ui
                                .allocate_exact_size(vec2(space::S05, space::S03), Sense::hover());
                            ui.painter().hline(
                                r.x_range(),
                                r.center().y,
                                Stroke::new(stroke::FOCUS, colormap::series(i)),
                            );
                            ui.label(font::LABEL.rich(*n).color(color::TEXT_SECONDARY));
                        }
                    });
                    ui.add_space(space::S03);
                    let plot = ui
                        .available_rect_before_wrap()
                        .shrink2(vec2(0.0, space::S03));
                    let p = ui.painter();
                    p.rect_filled(plot, radius::NONE, color::BACKGROUND);
                    for k in 1..5 {
                        let y = plot.top() + plot.height() * k as f32 / 5.0;
                        p.hline(plot.x_range(), y, stroke::border(color::BORDER_SUBTLE_00));
                    }
                    let pts: Vec<_> = (0..=50)
                        .map(|k| {
                            let t = k as f32 / 50.0;
                            pos2(
                                plot.left() + t * plot.width(),
                                plot.top() + plot.height() * (0.1 + 0.6 * t - 0.15 * t * t),
                            )
                        })
                        .collect();
                    p.add(egui::Shape::line(
                        pts,
                        Stroke::new(stroke::FOCUS, colormap::series(0)),
                    ));
                    p.add(egui::Shape::dashed_line(
                        &[
                            pos2(plot.left(), plot.bottom() - space::S03),
                            pos2(plot.right(), plot.bottom() - space::S03),
                        ],
                        Stroke::new(stroke::BORDER, colormap::series(1)),
                        space::S02,
                        space::S02,
                    ));
                });
        },
    );
    hairline(
        ui,
        pos2(right.left(), right.top()),
        pos2(right.left(), right.bottom()),
    );

    // Right inspector.
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(right).id_salt("mock-right"),
        |ui| {
            ui.painter()
                .rect_filled(right, radius::NONE, color::LAYER_01);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(space::S02, space::S02);
                    c::tool_window_header(ui, "Node · Tank", |ui| {
                        c::icon_button(ui, ControlSize::Xs, Icon::More, "More node actions");
                        c::icon_button(ui, ControlSize::Xs, Icon::Locate, "Locate on the canvas");
                    });
                    let lw = size::INSPECTOR_LABEL_WIDTH;
                    c::section_header(ui, "Identity");
                    c::property_row(ui, "Label", lw, |ui| {
                        Field::bare().show(ui, &mut st.text);
                    });
                    c::property_row(ui, "Type", lw, |ui| {
                        let w = ui.available_width();
                        let mut t = 1u8;
                        c::select(
                            ui,
                            "mock-type",
                            w,
                            &mut t,
                            &[(0, "Boundary"), (1, "Internal")],
                        );
                    });
                    c::section_header(ui, "Conditions");
                    for (l, v, u) in [
                        ("Pressure", "500000", "Pa"),
                        ("Temperature", "300", "K"),
                        ("Volume", "0.1", "m³"),
                        ("Heat input", "", "W"),
                    ] {
                        ui.push_id(l, |ui| {
                            c::property_row(ui, l, lw, |ui| {
                                let mut s = v.to_owned();
                                Field::bare().unit(u).show(ui, &mut s);
                            });
                        });
                    }
                    c::property_row(ui, "Gas cushion", lw, |ui| {
                        c::checkbox(ui, &mut st.check, "Entrapped gas");
                    });
                    c::section_header(ui, "Results at t = 5 s");
                    for (l, v) in [
                        ("Pressure", "225.6 kPa"),
                        ("Temperature", "239.0 K"),
                        ("Density", "3.288 kg/m³"),
                        ("Enthalpy", "240.2 kJ/kg"),
                    ] {
                        c::property_row(ui, l, lw, |ui| {
                            c::value(ui, v, color::TEXT_PRIMARY);
                        });
                    }
                });
        },
    );

    // Status bar.
    let sb = Rect::from_min_max(pos2(full.left(), full.bottom() - status_h), full.max);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(sb).id_salt("mock-status"),
        |ui| {
            ui.painter().rect_filled(sb, radius::NONE, color::LAYER_01);
            hairline(ui, sb.left_top(), sb.right_top());
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
                .show(ui, |ui| {
                    c::row(ui, status_h, |ui| {
                        ui.spacing_mut().item_spacing.x = space::S05;
                        c::status_item(
                            ui,
                            Some(Icon::Ok),
                            "Converged · 501 steps · 0.8 s",
                            color::SUPPORT_SUCCESS,
                        );
                        c::status_item(ui, Some(Icon::Warning), "0 issues", color::TEXT_SECONDARY);
                        c::status_item(
                            ui,
                            Some(Icon::Drop),
                            "Air · transient",
                            color::TEXT_SECONDARY,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            c::status_item(ui, None, "Units: SI", color::TEXT_SECONDARY);
                            c::status_item(ui, None, "Saved", color::TEXT_HELPER);
                        });
                    });
                });
        },
    );
}

/// `openflume-app --specimen`: the specimen as the whole window.
#[derive(Default)]
pub struct SpecimenApp {
    pub state: SpecimenState,
    styled: bool,
    edge_light: super::surface::EdgeLight,
}

impl SpecimenApp {
    pub fn new(page: Page) -> Self {
        SpecimenApp {
            state: SpecimenState {
                page,
                ..SpecimenState::default()
            },
            styled: false,
            edge_light: Default::default(),
        }
    }
}

impl eframe::App for SpecimenApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        if !self.styled {
            // Fonts are installed at the start of the next pass, and the
            // specimen names the semibold family: draw from the next frame.
            self.styled = true;
            super::theme::apply(ctx);
            ctx.request_repaint();
            return;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(color::BACKGROUND))
            .show(ui, |ui| page(ui, &mut self.state));
        self.edge_light.light_edges(ctx);
    }
}
