//! SHREDDER Surface Workbench UI (`UI_DESIGN_SPEC.txt` compliant).
//!
//! Renders:
//! 1. Right Inspector Surface Tool Palette (Create: SuperSurface, Blend, Grid, Extrude, Revolve,
//!    Sweep; Freeform & Modify: Freedom NURBS, Curve on Surf, Split Surface, Stitch & Heal) plus
//!    active tool & selected surface parameter inspectors and explicit Freedom NURBS "Edit CVs".
//! 2. Pinned Right-Panel Confirm / Cancel footer (only visible during active tool / Freedom CV edit).
//! 3. Plasticity-style circular floating `G0`/`G1`/`G2` continuity badges over join edges AND
//!    a sleek borderless cursor hover pill showing the exact hovered split/edge name.
//! 4. Borderless Disconnected-Points confirmation dialog ("Points are disconnected, do you want
//!    to consider them connected?").
//! 5. Borderless Export As STEP (AP214) modal (Selected / Visible Surfaces, mm / cm / m).

use bevy::prelude::*;
use bevy_egui::egui::{
    self, Area, Color32, CornerRadius, CursorIcon, Id, Order, Rect, Sense, pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::{
    cad_io::MeshExportFormat,
    cad_surface::{
        CadSurfaceData, ContinuityOrder, GordonLoftStyle, GordonNetworkMode, GordonParamMode,
        StepExportScope, StepExportUnit, StretchFillStyle, SurfaceBoundarySide, SurfaceEdgeBinding,
        SurfaceRecipe,
    },
    cad_tools::SnapMasks,
    setup_tools::{SetupAction, SetupWorkbenchState, render_unified_action_row},
    surface_tools::{
        IsoSlideDirection, SplitStitchSubMode, SurfaceAction, SurfacePickSlot, SurfaceToolKind,
        SurfaceWorkbenchState,
    },
    ui::{
        ShredderAccent, ShredderCheckbox, ShredderDialog, ShredderNumberField, ShredderPillButton,
        ShredderSegmentedControl, ShredderSwitch, active_palette, lerp_color, shredder_divider,
        text_font,
    },
    view_cube::WORKSPACE_MODE_SURFACE,
};

/// Lightweight snapshot of the currently selected NURBS surface passed to the Right Inspector UI.
pub struct SelectedSurfaceUiView<'a> {
    pub entity: Entity,
    pub name: &'a str,
    pub data: &'a mut CadSurfaceData,
    pub modified: &'a mut bool,
}

/// Returns `true` when the Right Surface Panel should pin its bottom Confirm / Cancel footer.
pub fn surface_right_panel_footer_active(
    wb: &SurfaceWorkbenchState,
    workspace_mode: usize,
) -> bool {
    if workspace_mode != WORKSPACE_MODE_SURFACE {
        return false;
    }
    let in_freedom_edit = wb.freedom_edit.is_some();
    let show_confirm = wb.has_confirmable_operation();
    let show_cancel = in_freedom_edit
        || wb.tool != SurfaceToolKind::Select
        || !wb.picked_edges.is_empty()
        || wb.split_target.is_some()
        || wb.stitch_first.is_some()
        || wb.loop_cut.is_some()
        || wb.datum_curve_on_surf.target_surface.is_some()
        || wb.datum_curve_on_surf.target_plane.is_some();
    show_confirm || show_cancel
}

/// Renders the pinned Confirm / Cancel action footer at the bottom of the Right Surface Panel.
/// Keeps the viewport bottom completely unobstructed while always giving immediate access to
/// Confirm (Enter) and Cancel (Esc) during surface creation and Freedom NURBS CV sculpting.
pub fn render_surface_right_panel_footer(
    ui: &mut egui::Ui,
    wb: &mut SurfaceWorkbenchState,
    workspace_mode: usize,
) {
    if !surface_right_panel_footer_active(wb, workspace_mode) {
        return;
    }

    let in_freedom_edit = wb.freedom_edit.is_some();
    let show_confirm = wb.has_confirmable_operation();
    let show_cancel = in_freedom_edit
        || wb.tool != SurfaceToolKind::Select
        || !wb.picked_edges.is_empty()
        || wb.split_target.is_some()
        || wb.stitch_first.is_some()
        || wb.loop_cut.is_some()
        || wb.datum_curve_on_surf.target_surface.is_some()
        || wb.datum_curve_on_surf.target_plane.is_some();

    let pal = active_palette(ui.ctx());
    let status_text = if let Some(ref session) = wb.freedom_edit {
        if wb.loop_cut.is_some() {
            "Loop Cut · Click surface (X / RMB switches U/V)".to_owned()
        } else if session.grab_modal.is_some() {
            "Move CVs (Snapping) · Click to place · Esc cancel".to_owned()
        } else if !session.selected_cage_edges.is_empty() {
            format!(
                "{} · {} Edge{} · Crease {:.0}%",
                if wb.tool == SurfaceToolKind::BezierPatch {
                    "Freedom Bézier"
                } else {
                    "Freedom NURBS"
                },
                session.selected_cage_edges.len(),
                if session.selected_cage_edges.len() == 1 { "" } else { "s" },
                session.active_crease * 100.0
            )
        } else if let Some(side) = session.selected_extrude_side {
            format!(
                "Freedom NURBS · Edge {} selected · Press E to Extrude",
                side.label()
            )
        } else {
            format!(
                "{} · {} CV{} selected",
                if wb.tool == SurfaceToolKind::BezierPatch {
                    "Freedom Bézier"
                } else {
                    "Freedom NURBS"
                },
                session.selected_cvs.len(),
                if session.selected_cvs.len() == 1 { "" } else { "s" }
            )
        }
    } else {
        match wb.tool {
            SurfaceToolKind::SuperSurface => format!(
                "SuperSurface · {} edges · {} rails · {} pts",
                wb.picked_edges.len(),
                wb.picked_guide_rails.len(),
                wb.picked_guide_points.len()
            ),
            SurfaceToolKind::Fill => format!(
                "Fill Surface · {} edges · {} rails · {} pts",
                wb.picked_edges.len(),
                wb.picked_guide_rails.len(),
                wb.picked_guide_points.len()
            ),
            SurfaceToolKind::BezierPatch => format!(
                "Freedom Bézier ({}×{} CVs) · {}",
                wb.bezier_deg_u + 1,
                wb.bezier_deg_v + 1,
                if wb.bezier_attach_edges {
                    format!("{}/4 boundary edges", wb.picked_edges.len())
                } else {
                    "Freeform U×V".to_owned()
                }
            ),
            SurfaceToolKind::Stretch => format!(
                "Stretch ({}) · {}/1–4 edges",
                wb.stretch_style.label(),
                wb.picked_edges.len()
            ),
            SurfaceToolKind::MultisectionLoft => format!(
                "Multi Loft · {} sections · {} rails · {} pts",
                wb.picked_edges.len(),
                wb.picked_guide_rails.len(),
                wb.picked_guide_points.len()
            ),
            SurfaceToolKind::Blend => format!("Blend · {}/2 edges", wb.picked_edges.len()),
            SurfaceToolKind::Grid => format!(
                "Gordon Grid · {} U · {} V · {} rails · {} pts",
                wb.picked_edges.len(),
                wb.picked_v_edges.len(),
                wb.picked_guide_rails.len(),
                wb.picked_guide_points.len()
            ),
            SurfaceToolKind::Extrude => format!("Extrude · {}/1 profile", wb.picked_edges.len()),
            SurfaceToolKind::Revolve => format!("Revolve · {}/1 profile", wb.picked_edges.len()),
            SurfaceToolKind::Sweep => format!("Sweep · {}/2 (Profile, Path)", wb.picked_edges.len()),
            SurfaceToolKind::CurveOnSurface => {
                if wb.curve_on_surf.target_entity.is_some() {
                    let axis = if wb.curve_on_surf.active_is_u { "U" } else { "V" };
                    let state = if wb.curve_on_surf.sliding {
                        "Sliding · Release = Sketch"
                    } else {
                        "Drag to slide · U/V/RMB flip"
                    };
                    format!("Loop-Cut · {axis}={:.2} · {state}", wb.curve_on_surf.param)
                } else {
                    "Loop-Cut on Surface · Hover any surface".to_owned()
                }
            }
            SurfaceToolKind::CurveOnSurfaceDatum => {
                let s = &wb.datum_curve_on_surf;
                if s.target_surface.is_some() && s.target_plane.is_some() {
                    if s.preview_curves.is_empty() {
                        "Curve using Datum · Plane does not intersect surface".to_owned()
                    } else {
                        format!(
                            "Curve using Datum · {} intersection curve(s) ready",
                            s.preview_curves.len()
                        )
                    }
                } else if s.target_surface.is_some() {
                    "Curve using Datum · Pick a Datum Plane intersecting the surface".to_owned()
                } else {
                    "Curve using Datum · Pick a Surface & a Datum Plane".to_owned()
                }
            }
            SurfaceToolKind::SplitStitchHeal => match wb.split_stitch_mode {
                SplitStitchSubMode::Split => {
                    if wb.split_cutter.is_some() {
                        "Split Surface · Ready to split".to_owned()
                    } else if wb.split_target.is_some() {
                        "Split Surface · Pick cutting surface, plane, or curve".to_owned()
                    } else {
                        "Split Surface · Pick target surface".to_owned()
                    }
                }
                SplitStitchSubMode::StitchHeal => {
                    if wb.stitch_second.is_some() {
                        "Stitch & Heal · Ready to heal seam".to_owned()
                    } else if wb.stitch_first.is_some() {
                        "Stitch & Heal · Pick 2nd surface edge".to_owned()
                    } else {
                        "Stitch & Heal · Pick 1st surface edge".to_owned()
                    }
                }
            },
            SurfaceToolKind::FreedomNurbs => {
                "Freedom NURBS · Right-click surface -> Edit CVs or create new patch".to_owned()
            }
            SurfaceToolKind::Select => String::new(),
        }
    };

    shredder_divider(ui);
    ui.add_space(6.0);
    if !status_text.is_empty() {
        ui.label(
            egui::RichText::new(&status_text)
                .font(text_font(10.5))
                .color(pal.text_muted),
        );
        ui.add_space(6.0);
    }

    let ok_tip = if in_freedom_edit {
        "Commit CV edits (Enter)"
    } else {
        "Build surface (Enter)"
    };
    let cancel_tip = if in_freedom_edit {
        "Revert CV edits (Esc)"
    } else {
        "Cancel active tool (Esc)"
    };
    let (footer_rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::hover());
    let (ok_clicked, cancel_clicked) = crate::ui::render_right_panel_confirm_cancel_footer(
        ui,
        footer_rect,
        show_confirm,
        "Confirm",
        ok_tip,
        true,
        show_cancel,
        "Cancel",
        cancel_tip,
    );
    if ok_clicked {
        if in_freedom_edit {
            wb.push_action(SurfaceAction::ConfirmFreedomEdit);
        } else {
            wb.push_action(SurfaceAction::ConfirmActiveTool);
        }
    }
    if cancel_clicked {
        if in_freedom_edit {
            wb.push_action(SurfaceAction::CancelFreedomEdit);
        } else {
            wb.push_action(SurfaceAction::CancelActiveTool);
        }
    }
}

/// Renders Plasticity-style circular floating `G0`/`G1`/`G2` badges directly over each join edge
/// in the 3D viewport AND a crisp borderless hover label next to the cursor when hovering split/edges.
pub fn render_surface_viewport_gn_badges(
    ctx: &egui::Context,
    wb: &mut SurfaceWorkbenchState,
    workspace_mode: usize,
) {
    if workspace_mode != WORKSPACE_MODE_SURFACE {
        return;
    }
    let pal = active_palette(ctx);

    // 1. Floating split/edge hover pill near cursor so out-of-sketch edge selection is crystal clear
    if let Some((cursor_pos, ref edge_label)) = wb.hovered_edge_screen {
        let vp = ctx.viewport_rect();
        let pill_pos = pos2(
            (cursor_pos.x + 16.0).min(vp.right() - 220.0),
            (cursor_pos.y - 26.0).max(vp.top() + 54.0),
        );
        Area::new(Id::new("surface_hover_edge_pill"))
            .order(Order::Tooltip)
            .interactable(false)
            .fixed_pos(pill_pos)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(pal.card_top.gamma_multiply(0.94))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                egui::RichText::new(icons::SELECTION)
                                    .font(crate::ui::icon_font(12.0))
                                    .color(pal.accent_primary),
                            );
                            ui.label(
                                egui::RichText::new(edge_label)
                                    .font(text_font(11.0))
                                    .color(pal.text_primary),
                            );
                        });
                    });
            });
    }

    // 1b. Floating Blender Loop-Cut Curve-on-Surface live readout pill
    if wb.tool == SurfaceToolKind::CurveOnSurface && wb.curve_on_surf.target_entity.is_some() {
        let vp = ctx.viewport_rect();
        let axis_lbl = if wb.curve_on_surf.active_is_u { "U-Iso" } else { "V-Iso" };
        let pct = (wb.curve_on_surf.param * 100.0).round() as i32;
        let hud_txt = if wb.curve_on_surf.sliding {
            format!(
                "SLIDING {axis_lbl} {pct}% · {} · Release to create Sketch · Shift 5% · Esc cancel",
                wb.curve_on_surf.target_name
            )
        } else {
            format!(
                "{axis_lbl} {pct}% · {} · Drag to slide & release for Sketch · U / V / RMB flip",
                wb.curve_on_surf.target_name
            )
        };
        let accent_col = if wb.curve_on_surf.sliding {
            pal.accent_green
        } else {
            pal.accent_primary
        };
        Area::new(Id::new("surface_loop_cut_hud_pill"))
            .order(Order::Tooltip)
            .interactable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(ctx, |ui| {
                let _ = vp;
                egui::Frame::NONE
                    .fill(pal.card_top.gamma_multiply(0.94))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            ui.label(
                                egui::RichText::new(icons::LINE_SEGMENTS)
                                    .font(crate::ui::icon_font(13.0))
                                    .color(accent_col),
                            );
                            ui.label(
                                egui::RichText::new(hud_txt)
                                    .font(text_font(11.0))
                                    .color(pal.text_primary),
                            );
                        });
                    });
            });
    }

    // 1c. Freedom NURBS Box Selection Marquee (matches Polyline Sketch Mode box select)
    if let Some(ref session) = wb.freedom_edit
        && let (Some(start_px), Some(curr_px)) = (session.box_select_start, session.box_select_current)
        && start_px.distance(curr_px) > 5.0
    {
        let rect = Rect::from_two_pos(
            pos2(start_px.x, start_px.y),
            pos2(curr_px.x, curr_px.y),
        );
        let painter = ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::new("freedom_box_select_marquee"),
        ));
        painter.rect_filled(
            rect,
            CornerRadius::same(2),
            pal.accent_primary.gamma_multiply(0.16),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(2),
            egui::Stroke::new(1.5, pal.accent_primary),
            egui::StrokeKind::Middle,
        );
    }

    // 1d. Curve on Surface using Datum Plane live floating HUD
    if wb.tool == SurfaceToolKind::CurveOnSurfaceDatum {
        let s = &wb.datum_curve_on_surf;
        let hud_txt = if s.target_surface.is_some() && s.target_plane.is_some() {
            if s.preview_curves.is_empty() {
                format!(
                    "Surface '{}' × Plane '{}' · No intersection found",
                    s.target_surface_name, s.target_plane_name
                )
            } else {
                format!(
                    "Surface '{}' × Plane '{}' · {} curve(s) · Enter / Confirm to create Sketch",
                    s.target_surface_name,
                    s.target_plane_name,
                    s.preview_curves.len()
                )
            }
        } else if s.target_surface.is_some() {
            format!(
                "Surface '{}' picked · Click a Datum Plane intersecting it",
                s.target_surface_name
            )
        } else {
            "Curve on Surface (Datum Plane) · Click a Surface and a Datum Plane".to_owned()
        };
        let accent_col = if !s.preview_curves.is_empty() {
            pal.accent_green
        } else {
            pal.accent_primary
        };
        Area::new(Id::new("surface_datum_curve_hud_pill"))
            .order(Order::Tooltip)
            .interactable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(pal.card_top.gamma_multiply(0.94))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            ui.label(
                                egui::RichText::new(icons::BEZIER_CURVE)
                                    .font(crate::ui::icon_font(13.0))
                                    .color(accent_col),
                            );
                            ui.label(
                                egui::RichText::new(hud_txt)
                                    .font(text_font(11.0))
                                    .color(pal.text_primary),
                            );
                        });
                    });
            });
    }

    if wb.badges.is_empty() {
        return;
    }
    let badges_snapshot = wb.badges.clone();

    for badge in badges_snapshot {
        let diameter = 28.0_f32;
        let id = Id::new((
            "surface_gn_badge",
            badge.edge_index,
            badge.for_selected_entity.map(|e| e.to_bits()).unwrap_or(0),
        ));
        Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(pos2(
                badge.screen_pos.x - diameter * 0.5,
                badge.screen_pos.y - diameter * 0.5,
            ))
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(diameter, diameter), Sense::click());
                if resp.hovered() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                }
                let hover_t = ctx.animate_bool_with_time(id.with("hov"), resp.hovered(), 0.16);
                let base_fill = match badge.continuity {
                    ContinuityOrder::G0 => pal.surface_hover,
                    ContinuityOrder::G1 => pal.accent_primary,
                    ContinuityOrder::G2 => pal.accent_secondary,
                    ContinuityOrder::G3 => Color32::from_rgb(148, 72, 245),
                    ContinuityOrder::G4 => Color32::from_rgb(235, 138, 22),
                    ContinuityOrder::G5 => pal.accent_green,
                };
                let fill = lerp_color(base_fill, pal.accent_white, hover_t * 0.18);
                let fg = match badge.continuity {
                    ContinuityOrder::G0 => pal.text_primary,
                    ContinuityOrder::G1
                    | ContinuityOrder::G2
                    | ContinuityOrder::G3
                    | ContinuityOrder::G4
                    | ContinuityOrder::G5 => Color32::WHITE,
                };
                let r = diameter * 0.5 * (1.0 + 0.08 * hover_t);
                ui.painter().circle_filled(
                    pos2(rect.center().x, rect.center().y + 1.5),
                    r + 1.0,
                    Color32::from_black_alpha(72),
                );
                ui.painter().circle_filled(rect.center(), r, fill);
                let badge_txt = if badge.continuity == ContinuityOrder::G0 {
                    "G0".to_owned()
                } else if badge.tangent_sign < 0.0 {
                    format!("{}-", badge.continuity.label())
                } else {
                    format!("{}+", badge.continuity.label())
                };
                let g = ui.painter().layout_no_wrap(
                    badge_txt,
                    text_font(10.0),
                    fg,
                );
                ui.painter().galley(
                    pos2(
                        rect.center().x - g.size().x * 0.5,
                        rect.center().y - g.size().y * 0.5,
                    ),
                    g,
                    fg,
                );

                // Subtle numbered edge index tag (E1, E2...) during draft edge selection
                if badge.for_selected_entity.is_none() {
                    let tag = format!("E{}", badge.edge_index + 1);
                    let tg = ui.painter().layout_no_wrap(tag, text_font(9.0), pal.text_primary);
                    let tag_bg = Rect::from_center_size(
                        pos2(rect.center().x, rect.top() - 7.0),
                        vec2(tg.size().x + 6.0, 12.0),
                    );
                    ui.painter()
                        .rect_filled(tag_bg, CornerRadius::same(6), pal.card_bottom.gamma_multiply(0.92));
                    ui.painter().galley(
                        pos2(
                            tag_bg.center().x - tg.size().x * 0.5,
                            tag_bg.center().y - tg.size().y * 0.5,
                        ),
                        tg,
                        pal.text_primary,
                    );
                }

                if resp.clicked() {
                    wb.push_action(SurfaceAction::CycleEdgeContinuity {
                        edge_index: badge.edge_index,
                        selected_entity: badge.for_selected_entity,
                    });
                }
                if resp.secondary_clicked() {
                    wb.push_action(SurfaceAction::FlipEdgeTangentSign {
                        edge_index: badge.edge_index,
                        selected_entity: badge.for_selected_entity,
                    });
                }
                let side_str = if badge.tangent_sign < 0.0 { "-1" } else { "+1" };
                let _ = resp.on_hover_text(format!(
                    "E{}: {} · {} ({side_str}) · Left-click: cycle G0–G5 · Right-click: flip side (+1/-1)",
                    badge.edge_index + 1,
                    badge.label,
                    badge.continuity.description()
                ));
            });
    }
}

/// Renders Sketch-Mode-style vertical squircle action rows for idle Surface Mode.
fn render_surface_action_rows(
    ui: &mut egui::Ui,
    wb: &mut SurfaceWorkbenchState,
    tools: &[(SurfaceToolKind, &str, &str)],
) {
    let width = ui.available_width().max(140.0);
    for &(kind, icon, tip) in tools {
        let enabled = kind != SurfaceToolKind::BezierPatch;
        let id_salt = format!("surf_idle_row_{:?}", kind);
        let resp = ui
            .add_enabled_ui(enabled, |ui| {
                render_unified_action_row(
                    ui,
                    width,
                    &id_salt,
                    icon,
                    kind.label(),
                    icons::PLUS,
                )
            })
            .inner
            .on_hover_text(tip);
        if enabled && resp.clicked() {
            wb.push_action(SurfaceAction::SetTool(kind));
        }
        ui.add_space(4.0);
    }
}

fn render_freedom_edit_subpanel(
    ui: &mut egui::Ui,
    wb: &mut SurfaceWorkbenchState,
    mut snap_masks: Option<&mut SnapMasks>,
) {
    let pal = active_palette(ui.ctx());
    if let Some((
        sel_count,
        sel_edge_count,
        sel_side,
        grab_active,
        active_crease,
        mut snap_open,
    )) = wb.freedom_edit.as_ref().map(|s| {
        (
            s.selected_cvs.len(),
            s.selected_cage_edges.len(),
            s.selected_extrude_side,
            s.grab_modal.is_some(),
            s.active_crease,
            s.snap_section_open,
        )
    }) {
        let status_line = if grab_active {
            "Modal Move Active (Snapping ON) · Click to place · Esc cancel".to_owned()
        } else if sel_edge_count > 0 {
            format!(
                "CV Edit Active · {} Cage Edge(s) · Crease {:.0}%",
                sel_edge_count,
                active_crease * 100.0
            )
        } else if let Some(side) = sel_side {
            format!(
                "CV Edit Active · Boundary {} selected · {} CV(s)",
                side.label(),
                sel_count
            )
        } else {
            format!("CV Edit Active · {} CV(s) selected", sel_count)
        };
        ui.label(
            egui::RichText::new(status_line)
                .font(text_font(10.5))
                .color(pal.text_primary),
        );
        ui.label(
            egui::RichText::new(
                "Click CV/Cage Edge = Select & Crease · Drag empty = Box Select · G = Move (Snapping)",
            )
            .font(text_font(9.5))
            .color(pal.text_subtle),
        );
        ui.add_space(6.0);

        ui.label(
            egui::RichText::new("VERTEX / EDGE CREASE (SMOOTH <-> SHARP)")
                .font(text_font(9.5))
                .color(pal.text_muted),
        );
        ui.add_space(3.0);
        if sel_edge_count > 0 || sel_count > 0 {
            let mut crease_pct = (active_crease * 100.0).clamp(0.0, 100.0);
            if ShredderNumberField::new(&mut crease_pct)
                .prefix("Sharpness")
                .unit("%")
                .range(0.0, 100.0)
                .speed(1.0)
                .decimals(0)
                .height(26.0)
                .show(ui)
                .on_hover_text(
                    "0% = Smooth SubD bend · 100% = Hard sharp crease along selected CVs or cage edges",
                )
                .changed()
            {
                wb.push_action(SurfaceAction::FreedomSetCrease(
                    (crease_pct / 100.0).clamp(0.0, 1.0),
                ));
            }
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (lbl, val, acc) in [
                    ("Smooth", 0.0_f32, ShredderAccent::White),
                    ("Soft", 0.4, ShredderAccent::Blue),
                    ("Semi", 0.7, ShredderAccent::Magenta),
                    ("Sharp", 1.0, ShredderAccent::Red),
                ] {
                    let is_cur = (active_crease - val).abs() < 0.05;
                    if ShredderPillButton::new(lbl)
                        .accent(acc)
                        .height(23.0)
                        .selected(is_cur)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::FreedomSetCrease(val));
                    }
                }
            });
        } else {
            ui.label(
                egui::RichText::new(
                    "Click any CV dot or cage edge segment to control Smooth <-> Sharp bend.",
                )
                .font(text_font(9.5))
                .color(pal.text_subtle),
            );
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ShredderPillButton::new("Hard Crease U")
                .accent(ShredderAccent::Magenta)
                .height(25.0)
                .show(ui)
                .on_hover_text("Insert a sharp C0 crease seam along U = 0.5")
                .clicked()
            {
                wb.push_action(SurfaceAction::FreedomInsertHardCrease {
                    is_u: true,
                    param: 0.5,
                });
            }
            if ShredderPillButton::new("Hard Crease V")
                .accent(ShredderAccent::Magenta)
                .height(25.0)
                .show(ui)
                .on_hover_text("Insert a sharp C0 crease seam along V = 0.5")
                .clicked()
            {
                wb.push_action(SurfaceAction::FreedomInsertHardCrease {
                    is_u: false,
                    param: 0.5,
                });
            }
        });
        ui.add_space(6.0);

        if wb.tool != SurfaceToolKind::BezierPatch {
            ui.label(
                egui::RichText::new("EXTRUDE EDGE SIDE")
                    .font(text_font(9.5))
                    .color(pal.text_muted),
            );
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for side in SurfaceBoundarySide::ALL {
                    let is_sel = sel_side == Some(side);
                    if ShredderPillButton::new(side.label())
                        .accent(if is_sel {
                            ShredderAccent::Green
                        } else {
                            ShredderAccent::Blue
                        })
                        .height(25.0)
                        .selected(is_sel)
                        .show(ui)
                        .on_hover_text(format!("Select {} boundary edge for Extrude (E)", side.label()))
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::FreedomSelectBoundarySide(side));
                    }
                }
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                let ext_lbl = if let Some(side) = sel_side {
                    format!("Extrude {} (E)", side.label())
                } else {
                    "Extrude (E)".to_owned()
                };
                if ShredderPillButton::new(&ext_lbl)
                    .icon(icons::ARROWS_OUT)
                    .accent(ShredderAccent::Blue)
                    .height(30.0)
                    .show(ui)
                    .clicked()
                {
                    wb.push_action(SurfaceAction::FreedomExtrudeSelected {
                        side_override: sel_side,
                    });
                }
                if ShredderPillButton::new("Loop Cut")
                    .icon(icons::SCISSORS)
                    .accent(ShredderAccent::Magenta)
                    .height(30.0)
                    .selected(wb.loop_cut.is_some())
                    .show(ui)
                    .clicked()
                {
                    wb.push_action(SurfaceAction::FreedomToggleLoopCut);
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ShredderPillButton::new("Deg U+")
                    .accent(ShredderAccent::Blue)
                    .height(28.0)
                    .show(ui)
                    .clicked()
                {
                    wb.push_action(SurfaceAction::FreedomElevateU);
                }
                if ShredderPillButton::new("Deg V+")
                    .accent(ShredderAccent::Blue)
                    .height(28.0)
                    .show(ui)
                    .clicked()
                {
                    wb.push_action(SurfaceAction::FreedomElevateV);
                }
            });
        } else {
            ui.label(
                egui::RichText::new("SELECT EDGE ROW / COL")
                    .font(text_font(9.5))
                    .color(pal.text_muted),
            );
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for side in SurfaceBoundarySide::ALL {
                    if ShredderPillButton::new(side.label())
                        .accent(ShredderAccent::Blue)
                        .height(24.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::FreedomSelectBoundarySide(side));
                    }
                }
            });
        }

        if let Some(masks) = snap_masks.as_deref_mut() {
            ui.add_space(8.0);
            shredder_divider(ui);
            ui.add_space(4.0);
            let content_w = ui.available_width().max(140.0);
            ui.horizontal(|ui| {
                ui.set_width(content_w);
                let caret = if snap_open {
                    icons::CARET_DOWN
                } else {
                    icons::CARET_RIGHT
                };
                let hdr = ui.add(
                    egui::Button::new(
                        egui::RichText::new(format!("{caret} SNAPPING"))
                            .font(text_font(10.0))
                            .strong()
                            .color(pal.text_muted),
                    )
                    .frame(false),
                );
                if hdr.clicked() {
                    snap_open = !snap_open;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ShredderPillButton::new("None")
                        .accent(ShredderAccent::White)
                        .height(20.0)
                        .show(ui)
                        .clicked()
                    {
                        masks.vertex = false;
                        masks.mesh_vertex = false;
                        masks.midpoint = false;
                        masks.intersect = false;
                        masks.edge = false;
                        masks.surface = false;
                        masks.grid = false;
                        masks.axes = false;
                    }
                    if ShredderPillButton::new("All")
                        .accent(ShredderAccent::Blue)
                        .height(20.0)
                        .show(ui)
                        .clicked()
                    {
                        masks.vertex = true;
                        masks.mesh_vertex = true;
                        masks.midpoint = true;
                        masks.intersect = true;
                        masks.edge = true;
                        masks.surface = true;
                        masks.grid = true;
                        masks.axes = true;
                    }
                });
            });
            if snap_open {
                ui.add_space(3.0);
                let col_w = ((content_w - 6.0) * 0.5).floor().max(72.0);
                egui::Grid::new("freedom_nurbs_snap_checks_grid")
                    .num_columns(2)
                    .spacing(vec2(6.0, 4.0))
                    .min_col_width(col_w)
                    .show(ui, |ui| {
                        ShredderCheckbox::new(&mut masks.vertex, "Vertex")
                            .box_size(16.0)
                            .show(ui);
                        ShredderCheckbox::new(&mut masks.midpoint, "Midpoint")
                            .box_size(16.0)
                            .show(ui);
                        ui.end_row();
                        ShredderCheckbox::new(&mut masks.intersect, "Intersect")
                            .box_size(16.0)
                            .show(ui);
                        ShredderCheckbox::new(&mut masks.edge, "Edge")
                            .box_size(16.0)
                            .show(ui);
                        ui.end_row();
                        ShredderCheckbox::new(&mut masks.surface, "Surface")
                            .box_size(16.0)
                            .show(ui);
                        ShredderCheckbox::new(&mut masks.grid, "Grid")
                            .box_size(16.0)
                            .show(ui);
                        ui.end_row();
                        ShredderCheckbox::new(&mut masks.axes, "Axes")
                            .box_size(16.0)
                            .show(ui);
                        ShredderCheckbox::new(&mut masks.mesh_vertex, "Mesh Vertex")
                            .box_size(16.0)
                            .show(ui);
                        ui.end_row();
                    });
            }
        }

        if let Some(ref mut s) = wb.freedom_edit {
            s.snap_section_open = snap_open;
        }
    }
}

/// Renders the Surface Workbench tool palette and inspector inside the Right Inspector Card.
#[allow(clippy::too_many_arguments)]
pub fn render_surface_right_inspector_section(
    ui: &mut egui::Ui,
    wb: &mut SurfaceWorkbenchState,
    workspace_mode: usize,
    mut selected_surface: Option<SelectedSurfaceUiView<'_>>,
    mut snap_masks: Option<&mut SnapMasks>,
    datum_pick_lists: (&[(Entity, String)], &[(Entity, String)]),
) {
    let pal = active_palette(ui.ctx());
    let in_surface_mode = workspace_mode == WORKSPACE_MODE_SURFACE;

    if !in_surface_mode && selected_surface.is_none() {
        return;
    }

    let in_active_tool = wb.tool != SurfaceToolKind::Select || wb.freedom_edit.is_some();

    // 0. Idle Surface Mode Creation Menu (Matches Sketch Mode's "Create New" layout,
    //    and disappears cleanly whenever you enter any surface tool OR edit a selected surface!)
    if in_surface_mode && !in_active_tool && selected_surface.is_none() {
        ui.label(
            egui::RichText::new("CREATE SURFACE")
                .font(text_font(10.0))
                .color(pal.text_muted),
        );
        ui.add_space(2.0);
        let create_tools: [(SurfaceToolKind, &str, &str); 9] = [
            (
                SurfaceToolKind::SuperSurface,
                icons::SPARKLE,
                "SuperSurface (Class-A Variational surface from 2–24+ boundary edges or closed loop + rails & points)",
            ),
            (
                SurfaceToolKind::Fill,
                icons::POLYGON,
                "Fill Surface (OCCT BRepFill_Filling + Anti-Sag Plate: 1 closed 2D/3D loop or 2–24+ edges + rails)",
            ),
            (
                SurfaceToolKind::Stretch,
                icons::FRAME_CORNERS,
                "Stretch / Fill Boundary 2–4 (exact Stretch, Coons, or Curved fill)",
            ),
            (
                SurfaceToolKind::MultisectionLoft,
                icons::WAVES,
                "Multisection Loft (SolidCraft Multi-Rail Loft: 2–32+ open/closed sections + Guide Rails & Points)",
            ),
            (
                SurfaceToolKind::Grid,
                icons::GRID_FOUR,
                "Gordon Grid (S = Sf + Sg - T: Domes, Half-Domes, Capsules, Squares, U/V networks + rails/points)",
            ),
            (
                SurfaceToolKind::Blend,
                icons::BEZIER_CURVE,
                "Blend Surface (2 edges with G0–G5 badges, Align & exact polyline/polygon edge detection)",
            ),
            (
                SurfaceToolKind::Extrude,
                icons::ARROW_UP,
                "Extrude profile curve with distance, draft, twist & crown",
            ),
            (
                SurfaceToolKind::Revolve,
                icons::ARROWS_CLOCKWISE,
                "Revolve profile curve around X, Y, or Z axis (supports ± angles)",
            ),
            (
                SurfaceToolKind::Sweep,
                icons::WAVE_SINE,
                "Sweep profile curve along path curve with Bishop frame",
            ),
        ];
        render_surface_action_rows(ui, wb, &create_tools);

        ui.add_space(4.0);
        shredder_divider(ui);
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new("FREEFORM & MODIFY")
                .font(text_font(10.0))
                .color(pal.text_muted),
        );
        ui.add_space(2.0);
        let modify_tools: [(SurfaceToolKind, &str, &str); 5] = [
            (
                SurfaceToolKind::FreedomNurbs,
                icons::POLYGON,
                "Freedom NURBS (Create patch or right-click surface -> Edit CVs; SubD Creases, Snapping, Box Select & Edge Extrude)",
            ),
            (
                SurfaceToolKind::BezierPatch,
                icons::SQUARES_FOUR,
                "Freedom Bézier (Temporarily disabled — improvements planned in a future update)",
            ),
            (
                SurfaceToolKind::CurveOnSurface,
                icons::LINE_SEGMENTS,
                "Loop-Cut Curve on Surface (drag/slide an edge on any surface, release -> Sketch)",
            ),
            (
                SurfaceToolKind::CurveOnSurfaceDatum,
                icons::BEZIER_CURVE,
                "Curve using Datum (intersects any Surface + Datum Plane -> Sketch stuck to Datum Plane)",
            ),
            (
                SurfaceToolKind::SplitStitchHeal,
                icons::SCISSORS,
                "Split, Stitch & Heal (split surfaces by surface/plane/curve OR stitch & heal edges between surfaces)",
            ),
        ];
        render_surface_action_rows(ui, wb, &modify_tools);

        if selected_surface.is_some() {
            ui.add_space(4.0);
            shredder_divider(ui);
            ui.add_space(4.0);
        }
    }

    // 1. Active Surface Creation / Editing Tool Configuration (when in Surface Mode)
    if in_surface_mode && in_active_tool {
        let active_title = if wb.freedom_edit.is_some() {
            if wb.tool == SurfaceToolKind::BezierPatch {
                "FREEDOM BÉZIER · CV & CREASE EDIT"
            } else {
                "FREEDOM NURBS · CV & CREASE EDIT"
            }
        } else {
            wb.tool.label()
        };
        ui.label(
            egui::RichText::new(active_title.to_uppercase())
                .font(text_font(10.5))
                .color(pal.text_muted),
        );
        ui.add_space(4.0);

        if wb.freedom_edit.is_some() {
            render_freedom_edit_subpanel(ui, wb, snap_masks.as_deref_mut());
        } else {
            match wb.tool {
                SurfaceToolKind::Blend
                | SurfaceToolKind::SuperSurface
                | SurfaceToolKind::Fill
                | SurfaceToolKind::Grid
                | SurfaceToolKind::Stretch
                | SurfaceToolKind::MultisectionLoft
                | SurfaceToolKind::BezierPatch => {
                if wb.tool == SurfaceToolKind::BezierPatch {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Attach Boundary Edges")
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderSwitch::new(&mut wb.bezier_attach_edges)
                                .size(26.0)
                                .show(ui)
                                .on_hover_text("Off (default): independent freeform U×V Bézier patch. On: pick 1–4 edges to stick boundaries onto.")
                                .changed()
                            {
                                if !wb.bezier_attach_edges {
                                    wb.picked_edges.clear();
                                }
                                wb.preview_dirty = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    if !wb.bezier_attach_edges {
                        if ShredderPillButton::new("Spawn Freedom Bézier")
                            .icon(icons::PLUS)
                            .accent(ShredderAccent::Green)
                            .height(30.0)
                            .show(ui)
                            .clicked()
                        {
                            wb.push_action(SurfaceAction::SpawnFreedomBezierPatch);
                        }
                        ui.add_space(6.0);
                    }
                }

                if wb.tool == SurfaceToolKind::Stretch {
                    ui.label(
                        egui::RichText::new("FILL STYLE (2–4 BOUNDARY)")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    ui.add_space(3.0);
                    let mut style_idx = match wb.stretch_style {
                        StretchFillStyle::Stretch => 0,
                        StretchFillStyle::Coons => 1,
                        StretchFillStyle::Curved => 2,
                    };
                    let style_opts = ["Stretch", "Coons", "Curved"];
                    if ShredderSegmentedControl::new(&mut style_idx, &style_opts)
                        .show(ui)
                        .changed()
                    {
                        wb.stretch_style = StretchFillStyle::ALL[style_idx.min(2)];
                        wb.preview_dirty = true;
                    }
                    ui.add_space(6.0);
                }

                if wb.tool == SurfaceToolKind::Grid {
                    let mut slot_idx = match wb.pick_slot {
                        SurfacePickSlot::Boundary => 0,
                        SurfacePickSlot::VCurve => 1,
                        SurfacePickSlot::GuideRail => 2,
                        SurfacePickSlot::GuidePoint => 3,
                    };
                    let opts = ["U-Curves", "V-Curves", "Rails", "Points"];
                    if ShredderSegmentedControl::new(&mut slot_idx, &opts)
                        .show(ui)
                        .changed()
                    {
                        wb.pick_slot = match slot_idx {
                            1 => SurfacePickSlot::VCurve,
                            2 => SurfacePickSlot::GuideRail,
                            3 => SurfacePickSlot::GuidePoint,
                            _ => SurfacePickSlot::Boundary,
                        };
                    }
                    ui.add_space(6.0);
                } else if matches!(
                    wb.tool,
                    SurfaceToolKind::SuperSurface
                        | SurfaceToolKind::Fill
                        | SurfaceToolKind::MultisectionLoft
                ) {
                    let mut slot_idx = match wb.pick_slot {
                        SurfacePickSlot::Boundary | SurfacePickSlot::VCurve => 0,
                        SurfacePickSlot::GuideRail => 1,
                        SurfacePickSlot::GuidePoint => 2,
                    };
                    let first_lbl = if wb.tool == SurfaceToolKind::MultisectionLoft {
                        "Sections"
                    } else {
                        "Edges"
                    };
                    let opts = [first_lbl, "Rails", "Points"];
                    if ShredderSegmentedControl::new(&mut slot_idx, &opts)
                        .show(ui)
                        .changed()
                    {
                        wb.pick_slot = match slot_idx {
                            1 => SurfacePickSlot::GuideRail,
                            2 => SurfacePickSlot::GuidePoint,
                            _ => SurfacePickSlot::Boundary,
                        };
                    }
                    ui.add_space(6.0);
                }

                let hint = match wb.tool {
                    SurfaceToolKind::Blend => format!(
                        "Selected {}/2 edges (supports single polyline/polygon edges!) · Click Gn badges",
                        wb.picked_edges.len()
                    ),
                    SurfaceToolKind::BezierPatch => {
                        if !wb.bezier_attach_edges {
                            format!(
                                "Freeform ({}×{} CVs) · Edges NOT auto-attached",
                                wb.bezier_deg_u + 1,
                                wb.bezier_deg_v + 1
                            )
                        } else if wb.picked_edges.is_empty() {
                            format!(
                                "Boundary Attach ON ({}×{} CVs) · Click 1–4 edges",
                                wb.bezier_deg_u + 1,
                                wb.bezier_deg_v + 1
                            )
                        } else {
                            format!(
                                "Fitted to {}/4 boundary edge(s) ({}×{} CVs)",
                                wb.picked_edges.len(),
                                wb.bezier_deg_u + 1,
                                wb.bezier_deg_v + 1
                            )
                        }
                    }
                    SurfaceToolKind::Stretch => format!(
                        "Selected {}/2–4 boundary curves ({}) · Works on XY, Datum & Surface edges",
                        wb.picked_edges.len(),
                        wb.stretch_style.label()
                    ),
                    SurfaceToolKind::MultisectionLoft => format!(
                        "SolidCraft Multi-Rail Loft: {} section(s) · {} rails · {} pts",
                        wb.picked_edges.len(),
                        wb.picked_guide_rails.len(),
                        wb.picked_guide_points.len()
                    ),
                    SurfaceToolKind::Grid => format!(
                        "Gordon (Sf+Sg-T): {} U · {} V · {} rails · {} pts (1 closed shape or U×V net)",
                        wb.picked_edges.len(),
                        wb.picked_v_edges.len(),
                        wb.picked_guide_rails.len(),
                        wb.picked_guide_points.len()
                    ),
                    SurfaceToolKind::SuperSurface => format!(
                        "Class-A SuperSurface: {} boundary edge(s) · {} rails · {} pts",
                        wb.picked_edges.len(),
                        wb.picked_guide_rails.len(),
                        wb.picked_guide_points.len()
                    ),
                    SurfaceToolKind::Fill => format!(
                        "BRepFill Filling: {} boundary edge(s) (1–24+) · {} rails · {} pts",
                        wb.picked_edges.len(),
                        wb.picked_guide_rails.len(),
                        wb.picked_guide_points.len()
                    ),
                    _ => String::new(),
                };
                ui.label(
                    egui::RichText::new(hint)
                        .font(text_font(10.5))
                        .color(pal.text_subtle),
                );
                ui.add_space(4.0);

                // Per-edge / per-section continuity list
                let item_prefix = if wb.tool == SurfaceToolKind::MultisectionLoft {
                    "S"
                } else {
                    "E"
                };
                let mut edge_updates: Vec<SurfaceAction> = Vec::new();
                for (idx, eb) in wb.picked_edges.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{item_prefix}{}. {}",
                                idx + 1,
                                eb.display_label
                            ))
                                .font(text_font(10.5))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderPillButton::new(icons::X)
                                .accent(ShredderAccent::Red)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                edge_updates.push(SurfaceAction::RemoveEdge(idx));
                            }
                            if ShredderPillButton::new(icons::ARROWS_LEFT_RIGHT)
                                .accent(ShredderAccent::Blue)
                                .height(24.0)
                                .selected(eb.flip)
                                .show(ui)
                                .clicked()
                            {
                                edge_updates.push(SurfaceAction::FlipEdge(idx));
                            }
                            let sign_lbl = if eb.tangent_sign < 0.0 { "-1" } else { "+1" };
                            if ShredderPillButton::new(sign_lbl)
                                .accent(if eb.tangent_sign < 0.0 {
                                    ShredderAccent::Magenta
                                } else {
                                    ShredderAccent::White
                                })
                                .height(24.0)
                                .selected(eb.tangent_sign < 0.0)
                                .show(ui)
                                .on_hover_text("Flip Gn tangent bend side (+1 / -1)")
                                .clicked()
                            {
                                edge_updates.push(SurfaceAction::FlipEdgeTangentSign {
                                    edge_index: idx,
                                    selected_entity: None,
                                });
                            }
                            let g_accent = match eb.continuity {
                                ContinuityOrder::G0 => ShredderAccent::White,
                                ContinuityOrder::G1 => ShredderAccent::Blue,
                                ContinuityOrder::G2 | ContinuityOrder::G3 => ShredderAccent::Magenta,
                                ContinuityOrder::G4 | ContinuityOrder::G5 => ShredderAccent::Green,
                            };
                            if ShredderPillButton::new(eb.continuity.label())
                                .accent(g_accent)
                                .height(24.0)
                                .selected(true)
                                .show(ui)
                                .on_hover_text(format!(
                                    "{} — click to cycle G0–G5",
                                    eb.continuity.description()
                                ))
                                .clicked()
                            {
                                edge_updates.push(SurfaceAction::CycleEdgeContinuity {
                                    edge_index: idx,
                                    selected_entity: None,
                                });
                            }
                        });
                    });
                }
                for act in edge_updates {
                    wb.push_action(act);
                }

                if !wb.picked_v_edges.is_empty() && wb.tool == SurfaceToolKind::Grid {
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new("V-CURVES (Sg)")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    let mut v_acts = Vec::new();
                    for (idx, ve) in wb.picked_v_edges.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("V{}. {}", idx + 1, ve.display_label))
                                    .font(text_font(10.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ShredderPillButton::new(icons::X)
                                    .accent(ShredderAccent::Red)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    v_acts.push(SurfaceAction::RemoveVCurve(idx));
                                }
                                if ShredderPillButton::new(icons::ARROWS_LEFT_RIGHT)
                                    .accent(ShredderAccent::Blue)
                                    .height(22.0)
                                    .show(ui)
                                    .on_hover_text("Flip V-curve direction")
                                    .clicked()
                                {
                                    v_acts.push(SurfaceAction::FlipVCurve(idx));
                                }
                            });
                        });
                    }
                    for act in v_acts {
                        wb.push_action(act);
                    }
                }

                if !wb.picked_edges.is_empty()
                    && (matches!(
                        wb.tool,
                        SurfaceToolKind::SuperSurface
                            | SurfaceToolKind::Fill
                            | SurfaceToolKind::Grid
                            | SurfaceToolKind::Stretch
                            | SurfaceToolKind::MultisectionLoft
                    ) || (wb.tool == SurfaceToolKind::BezierPatch && wb.bezier_attach_edges))
                    && wb.picked_edges.iter().any(|e| {
                        matches!(
                            e.source,
                            crate::cad_surface::SurfaceEdgeSource::SketchCurve { .. }
                        )
                    })
                {
                    ui.add_space(4.0);
                    if ShredderPillButton::new("Auto-Chain Sketch Loop")
                        .icon(icons::LINK)
                        .accent(ShredderAccent::Blue)
                        .height(24.0)
                        .show(ui)
                        .on_hover_text("Automatically walk touching 2D/3D curves in the same sketch into a closed boundary loop")
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::AutoChainSketchLoop);
                    }
                }

                // Optional rails & per-rail influence scrubbers (0% = ignore, 100% = exact touch)
                if !wb.picked_guide_rails.is_empty() {
                    ui.add_space(4.0);
                    let mut rm_rail = None;
                    let mut inf_updates: Vec<(usize, f32)> = Vec::new();
                    for (idx, (_, lbl, inf)) in wb.picked_guide_rails.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("Rail {}: {lbl}", idx + 1))
                                    .font(text_font(10.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ShredderPillButton::new(icons::X)
                                    .accent(ShredderAccent::Red)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    rm_rail = Some(idx);
                                }
                            });
                        });
                        let mut inf_pct = (*inf * 100.0).clamp(0.0, 100.0);
                        if ShredderNumberField::new(&mut inf_pct)
                            .prefix("Influence")
                            .unit("%")
                            .range(0.0, 100.0)
                            .speed(1.0)
                            .decimals(0)
                            .height(24.0)
                            .show(ui)
                            .on_hover_text("0% ignores this rail · 100% touches it smoothly & exactly")
                            .changed()
                        {
                            inf_updates.push((idx, (inf_pct / 100.0).clamp(0.0, 1.0)));
                        }
                        ui.add_space(2.0);
                    }
                    for (index, influence) in inf_updates {
                        wb.push_action(SurfaceAction::SetGuideRailInfluence { index, influence });
                    }
                    if let Some(i) = rm_rail {
                        wb.push_action(SurfaceAction::RemoveGuideRail(i));
                    }
                }
                if !wb.picked_guide_points.is_empty() {
                    ui.add_space(4.0);
                    let mut rm_pt = None;
                    for (idx, _) in wb.picked_guide_points.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("Guide Point #{}", idx + 1))
                                    .font(text_font(10.0))
                                    .color(pal.text_muted),
                            );
                            if ShredderPillButton::new(icons::X)
                                .accent(ShredderAccent::Red)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                rm_pt = Some(idx);
                            }
                        });
                    }
                    if let Some(i) = rm_pt {
                        wb.push_action(SurfaceAction::RemoveGuidePoint(i));
                    }
                }

                ui.add_space(6.0);
                shredder_divider(ui);
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Align Parent Tangents")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(&mut wb.align).size(26.0).show(ui).changed() {
                            wb.preview_dirty = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Auto-Smooth Mesh")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(&mut wb.auto_smooth)
                            .size(26.0)
                            .show(ui)
                            .changed()
                        {
                            wb.preview_dirty = true;
                        }
                    });
                });
                ui.add_space(6.0);

                if wb.tool == SurfaceToolKind::Blend {
                    if ShredderNumberField::new(&mut wb.tension)
                        .prefix("Tension")
                        .unit("")
                        .range(0.2, 2.2)
                        .speed(0.01)
                        .decimals(2)
                        .height(28.0)
                        .show(ui)
                        .changed()
                    {
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    if ShredderNumberField::new(&mut wb.bulge)
                        .prefix("Bulge")
                        .unit("")
                        .range(0.3, 2.0)
                        .speed(0.01)
                        .decimals(2)
                        .height(28.0)
                        .show(ui)
                        .changed()
                    {
                        wb.preview_dirty = true;
                    }
                } else if wb.tool == SurfaceToolKind::SuperSurface {
                    ui.label(
                        egui::RichText::new("CLASS-A VARIATIONAL SUPERSURFACE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    ui.add_space(4.0);
                    let mut fair_pct = wb.fairness * 100.0;
                    if ShredderNumberField::new(&mut fair_pct)
                        .prefix("Fairness")
                        .unit("%")
                        .range(10.0, 150.0)
                        .speed(0.5)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.fairness = (fair_pct / 100.0).clamp(0.1, 1.5);
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    let mut flat_pct = wb.flatness * 100.0;
                    if ShredderNumberField::new(&mut flat_pct)
                        .prefix("Flatness")
                        .unit("%")
                        .range(0.0, 100.0)
                        .speed(0.5)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.flatness = (flat_pct / 100.0).clamp(0.0, 1.0);
                        wb.preview_dirty = true;
                    }
                } else if wb.tool == SurfaceToolKind::Fill {
                    ui.label(
                        egui::RichText::new("OCCT BRepFill_Filling + ANTI-SAG PLATE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    ui.add_space(4.0);
                    let mut deg_f = wb.fill_degree as f32;
                    if ShredderNumberField::new(&mut deg_f)
                        .prefix("Degree")
                        .unit("")
                        .range(2.0, 5.0)
                        .speed(0.1)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("OCCT GeomPlate polynomial degree (default = 3)")
                        .changed()
                    {
                        wb.fill_degree = deg_f.round().clamp(2.0, 5.0) as u8;
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    let mut pts_f = wb.fill_nb_pts_on_cur as f32;
                    if ShredderNumberField::new(&mut pts_f)
                        .prefix("Pts / Curve")
                        .unit("")
                        .range(16.0, 48.0)
                        .speed(0.5)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Boundary & rail sampling density per edge")
                        .changed()
                    {
                        wb.fill_nb_pts_on_cur = pts_f.round().clamp(16.0, 48.0) as u8;
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    let mut iter_f = wb.fill_nb_iter as f32;
                    if ShredderNumberField::new(&mut iter_f)
                        .prefix("Iterations")
                        .unit("")
                        .range(2.0, 8.0)
                        .speed(0.1)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Augmented-Lagrangian boundary-lock passes")
                        .changed()
                    {
                        wb.fill_nb_iter = iter_f.round().clamp(2.0, 8.0) as u8;
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Anisotropy")
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderSwitch::new(&mut wb.fill_anisotropy)
                                .size(26.0)
                                .show(ui)
                                .on_hover_text("Anisotropic UV metric scaling for elongated 2D/3D shapes")
                                .changed()
                            {
                                wb.preview_dirty = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let mut fair_pct = wb.fairness * 100.0;
                    if ShredderNumberField::new(&mut fair_pct)
                        .prefix("Fairness")
                        .unit("%")
                        .range(10.0, 100.0)
                        .speed(0.5)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.fairness = (fair_pct / 100.0).clamp(0.1, 1.0);
                        wb.preview_dirty = true;
                    }
                } else if wb.tool == SurfaceToolKind::Grid {
                    ui.label(
                        egui::RichText::new("GORDON NETWORK & REGULAR SHAPES")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    ui.add_space(3.0);
                    let mut mode_idx = match wb.gordon_network_mode {
                        crate::cad_surface::GordonNetworkMode::Auto => 0,
                        crate::cad_surface::GordonNetworkMode::UvNetwork => 1,
                        crate::cad_surface::GordonNetworkMode::DomeCap => 2,
                    };
                    if ShredderSegmentedControl::new(&mut mode_idx, &["Auto", "U×V Net", "Dome Cap"])
                        .show(ui)
                        .changed()
                    {
                        wb.gordon_network_mode = match mode_idx {
                            1 => crate::cad_surface::GordonNetworkMode::UvNetwork,
                            2 => crate::cad_surface::GordonNetworkMode::DomeCap,
                            _ => crate::cad_surface::GordonNetworkMode::Auto,
                        };
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    let mut loft_idx = match wb.gordon_loft_style {
                        crate::cad_surface::GordonLoftStyle::SmoothCubic => 0,
                        crate::cad_surface::GordonLoftStyle::RuledLinear => 1,
                        crate::cad_surface::GordonLoftStyle::FairSurface => 2,
                    };
                    if ShredderSegmentedControl::new(&mut loft_idx, &["Cubic", "Ruled", "Fair"])
                        .show(ui)
                        .changed()
                    {
                        wb.gordon_loft_style = match loft_idx {
                            1 => crate::cad_surface::GordonLoftStyle::RuledLinear,
                            2 => crate::cad_surface::GordonLoftStyle::FairSurface,
                            _ => crate::cad_surface::GordonLoftStyle::SmoothCubic,
                        };
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    let mut param_idx = match wb.gordon_param_mode {
                        crate::cad_surface::GordonParamMode::Intersection => 0,
                        crate::cad_surface::GordonParamMode::UniformArc => 1,
                    };
                    if ShredderSegmentedControl::new(&mut param_idx, &["Intersect", "Uniform"])
                        .show(ui)
                        .changed()
                    {
                        wb.gordon_param_mode = if param_idx == 1 {
                            crate::cad_surface::GordonParamMode::UniformArc
                        } else {
                            crate::cad_surface::GordonParamMode::Intersection
                        };
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    if ShredderNumberField::new(&mut wb.gordon_crown)
                        .prefix("Dome Crown")
                        .unit("")
                        .range(-1.5, 2.0)
                        .speed(0.02)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Height ratio over closed loop / boundary (1.0 = hemisphere height)")
                        .changed()
                    {
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    if ShredderNumberField::new(&mut wb.gordon_tension)
                        .prefix("Tension")
                        .unit("")
                        .range(0.2, 2.0)
                        .speed(0.02)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    let mut fair_pct = wb.fairness * 100.0;
                    if ShredderNumberField::new(&mut fair_pct)
                        .prefix("Fairness")
                        .unit("%")
                        .range(10.0, 100.0)
                        .speed(0.5)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.fairness = (fair_pct / 100.0).clamp(0.1, 1.0);
                        wb.preview_dirty = true;
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Show Sf + Sg - T")
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderSwitch::new(&mut wb.gordon_show_decomposition)
                                .size(26.0)
                                .show(ui)
                                .on_hover_text("Preview green U-loft Sf, blue V-loft Sg, red T & intersection points")
                                .changed()
                            {
                                wb.preview_dirty = true;
                            }
                        });
                    });
                } else if wb.tool == SurfaceToolKind::BezierPatch {
                    ui.label(
                        egui::RichText::new("FREEDOM BÉZIER (INDEPENDENT U × V)")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    ui.add_space(4.0);
                    let mut cu_f = (wb.bezier_deg_u + 1) as f32;
                    if ShredderNumberField::new(&mut cu_f)
                        .prefix("U CVs")
                        .unit("")
                        .range(2.0, 8.0)
                        .speed(0.1)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Independent U-direction control point count (2..8)")
                        .changed()
                    {
                        wb.bezier_deg_u = (cu_f.round().clamp(2.0, 8.0) as u8).saturating_sub(1);
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    let mut cv_f = (wb.bezier_deg_v + 1) as f32;
                    if ShredderNumberField::new(&mut cv_f)
                        .prefix("V CVs")
                        .unit("")
                        .range(2.0, 8.0)
                        .speed(0.1)
                        .decimals(0)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Independent V-direction control point count (2..8)")
                        .changed()
                    {
                        wb.bezier_deg_v = (cv_f.round().clamp(2.0, 8.0) as u8).saturating_sub(1);
                        wb.preview_dirty = true;
                    }
                    ui.add_space(3.0);
                    if ShredderNumberField::new(&mut wb.bezier_crown)
                        .prefix("Crown")
                        .unit("m")
                        .range(-3.0, 3.0)
                        .speed(0.02)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        wb.preview_dirty = true;
                    }
                    if !wb.bezier_attach_edges || wb.picked_edges.is_empty() {
                        ui.add_space(3.0);
                        if ShredderNumberField::new(&mut wb.bezier_width)
                            .prefix("Width")
                            .unit("m")
                            .range(0.2, 20.0)
                            .speed(0.05)
                            .decimals(2)
                            .height(26.0)
                            .show(ui)
                            .changed()
                        {
                            wb.preview_dirty = true;
                        }
                        ui.add_space(3.0);
                        if ShredderNumberField::new(&mut wb.bezier_depth)
                            .prefix("Depth")
                            .unit("m")
                            .range(0.2, 20.0)
                            .speed(0.05)
                            .decimals(2)
                            .height(26.0)
                            .show(ui)
                            .changed()
                        {
                            wb.preview_dirty = true;
                        }
                    }
                    ui.add_space(4.0);
                    if ShredderNumberField::new(&mut wb.bezier_eval_u)
                        .prefix("de Casteljau u")
                        .unit("")
                        .range(0.0, 1.0)
                        .speed(0.01)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {}
                    ui.add_space(3.0);
                    if ShredderNumberField::new(&mut wb.bezier_eval_v)
                        .prefix("de Casteljau v")
                        .unit("")
                        .range(0.0, 1.0)
                        .speed(0.01)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {}
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Green Control Cage").font(text_font(11.0)).color(pal.text_primary));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(&mut wb.bezier_show_cage).size(26.0).show(ui);
                        });
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("de Casteljau Slice").font(text_font(11.0)).color(pal.text_primary));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(&mut wb.bezier_show_de_casteljau).size(26.0).show(ui);
                        });
                    });
                } else if wb.tool == SurfaceToolKind::MultisectionLoft {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Smooth Cubic Sections")
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderSwitch::new(&mut wb.loft_smooth)
                                .size(26.0)
                                .show(ui)
                                .on_hover_text("On = Smooth cubic B-Spline loft · Off = Ruled linear transitions")
                                .changed()
                            {
                                wb.preview_dirty = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Closed Loft Loop")
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderSwitch::new(&mut wb.loft_closed)
                                .size(26.0)
                                .show(ui)
                                .on_hover_text("Wrap last section smoothly back to first section (3+ sections)")
                                .changed()
                            {
                                wb.preview_dirty = true;
                            }
                        });
                    });
                }
            }
            SurfaceToolKind::Extrude => {
                let prof_txt = wb
                    .picked_edges
                    .first()
                    .map(|e| format!("Profile: {}", e.display_label))
                    .unwrap_or_else(|| "Click any visible sketch or surface edge".to_owned());
                ui.label(
                    egui::RichText::new(prof_txt)
                        .font(text_font(10.5))
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                let dirs = ["+Z", "+X", "+Y", "-Z"];
                if ShredderSegmentedControl::new(&mut wb.extrude_dir_idx, &dirs)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(6.0);
                if ShredderNumberField::new(&mut wb.extrude_distance)
                    .prefix("Distance")
                    .unit("m")
                    .range(-50.0, 50.0)
                    .speed(0.02)
                    .decimals(3)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(&mut wb.extrude_draft_deg)
                    .prefix("Draft")
                    .unit("°")
                    .range(-45.0, 45.0)
                    .speed(0.25)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(&mut wb.extrude_twist_deg)
                    .prefix("Twist")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(0.5)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(&mut wb.extrude_crown)
                    .prefix("Crown")
                    .unit("")
                    .range(-5.0, 5.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
            }
            SurfaceToolKind::Revolve => {
                let prof_txt = wb
                    .picked_edges
                    .first()
                    .map(|e| format!("Profile: {}", e.display_label))
                    .unwrap_or_else(|| "Click any visible sketch or surface edge".to_owned());
                ui.label(
                    egui::RichText::new(prof_txt)
                        .font(text_font(10.5))
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                let axes = ["Z Axis", "X Axis", "Y Axis"];
                if ShredderSegmentedControl::new(&mut wb.revolve_axis_idx, &axes)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(6.0);
                if ShredderNumberField::new(&mut wb.revolve_angle_deg)
                    .prefix("Angle")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(1.0)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let dir_lbl = if wb.revolve_angle_deg < 0.0 {
                        "Reverse (−)"
                    } else {
                        "Forward (+)"
                    };
                    ui.label(
                        egui::RichText::new(format!("Direction: {dir_lbl}"))
                            .font(text_font(10.0))
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderPillButton::new("Flip ±")
                            .accent(if wb.revolve_angle_deg < 0.0 {
                                ShredderAccent::Magenta
                            } else {
                                ShredderAccent::Blue
                            })
                            .height(24.0)
                            .selected(wb.revolve_angle_deg < 0.0)
                            .show(ui)
                            .on_hover_text("Reverse revolve angle direction (+ / -)")
                            .clicked()
                        {
                            wb.revolve_angle_deg = if wb.revolve_angle_deg.abs() < 1.0 {
                                -180.0
                            } else {
                                -wb.revolve_angle_deg
                            };
                            wb.preview_dirty = true;
                        }
                    });
                });
                ui.add_space(4.0);
                if ShredderNumberField::new(&mut wb.revolve_radial_tension)
                    .prefix("Radial Tension")
                    .unit("")
                    .range(0.4, 2.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
            }
            SurfaceToolKind::Sweep => {
                let p_txt = wb
                    .picked_edges
                    .first()
                    .map(|e| format!("1. Profile: {}", e.display_label))
                    .unwrap_or_else(|| "1. Click Profile edge".to_owned());
                let path_txt = wb
                    .picked_edges
                    .get(1)
                    .map(|e| format!("2. Path: {}", e.display_label))
                    .unwrap_or_else(|| "2. Click Path curve".to_owned());
                ui.label(egui::RichText::new(p_txt).font(text_font(10.5)).color(pal.text_primary));
                ui.label(egui::RichText::new(path_txt).font(text_font(10.5)).color(pal.text_muted));
                ui.add_space(6.0);
                if ShredderNumberField::new(&mut wb.sweep_scale_end)
                    .prefix("End Scale")
                    .unit("x")
                    .range(0.1, 4.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(&mut wb.sweep_twist_deg)
                    .prefix("Twist")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(0.5)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    wb.preview_dirty = true;
                }
            }
            SurfaceToolKind::FreedomNurbs => {
                ui.label(
                    egui::RichText::new(
                        "Create a new freeform patch, or right-click any Freedom NURBS surface -> 'Edit CVs' to sculpt with Creases, Snapping, Box Select, and Edge Extrude.",
                    )
                    .font(text_font(10.5))
                    .color(pal.text_subtle),
                );
                ui.add_space(6.0);
                if ShredderPillButton::new("New Freedom Patch")
                    .icon(icons::PLUS)
                    .accent(ShredderAccent::Magenta)
                    .height(32.0)
                    .show(ui)
                    .clicked()
                {
                    wb.push_action(SurfaceAction::SpawnFreedomPatch);
                }
            }
            SurfaceToolKind::CurveOnSurface => {
                ui.label(
                    egui::RichText::new("SLIDE DIRECTION")
                        .font(text_font(9.5))
                        .color(pal.text_muted),
                );
                ui.add_space(3.0);
                let mut dir_idx = match wb.curve_on_surf.direction_mode {
                    IsoSlideDirection::Auto => 0,
                    IsoSlideDirection::U => 1,
                    IsoSlideDirection::V => 2,
                };
                let dir_opts = ["Auto", "U-Iso", "V-Iso"];
                if ShredderSegmentedControl::new(&mut dir_idx, &dir_opts)
                    .show(ui)
                    .changed()
                {
                    wb.curve_on_surf.direction_mode = IsoSlideDirection::ALL[dir_idx.min(2)];
                }
                ui.add_space(6.0);

                if wb.curve_on_surf.target_entity.is_some() {
                    let axis_lbl = if wb.curve_on_surf.active_is_u { "U-Iso" } else { "V-Iso" };
                    let state_lbl = if wb.curve_on_surf.sliding {
                        "Sliding (release = create Sketch)"
                    } else {
                        "Hovering (click & drag to slide)"
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "Target: {} · {} = {:.2}",
                            wb.curve_on_surf.target_name, axis_lbl, wb.curve_on_surf.param
                        ))
                        .font(text_font(10.5))
                        .color(pal.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(state_lbl)
                            .font(text_font(10.0))
                            .color(if wb.curve_on_surf.sliding {
                                pal.accent_green
                            } else {
                                pal.accent_primary
                            }),
                    );
                    ui.add_space(4.0);
                }

                ui.label(
                    egui::RichText::new(
                        "Hover any visible surface to preview a loop-cut edge. Click & drag to slide it smoothly across the surface — releasing spawns an independent 3D Sketch.\nU / V / Right-click flips direction · Shift snaps 5% · Esc cancels.",
                    )
                    .font(text_font(10.5))
                    .color(pal.text_subtle),
                );
            }
            SurfaceToolKind::CurveOnSurfaceDatum => {
                let picked_surf = wb.datum_curve_on_surf.target_surface;
                let picked_surf_name = wb.datum_curve_on_surf.target_surface_name.clone();
                let picked_plane = wb.datum_curve_on_surf.target_plane;
                let picked_plane_name = wb.datum_curve_on_surf.target_plane_name.clone();
                let preview_count = wb.datum_curve_on_surf.preview_curves.len();

                ui.label(
                    egui::RichText::new(
                        "Intersects a Surface with a Datum Plane passing through it and creates a normal Sketch stuck to that Datum Plane (can be copied out as 3D like any sketch).",
                    )
                    .font(text_font(10.0))
                    .color(pal.text_subtle),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    let s_txt = if picked_surf.is_some() {
                        format!("1. Surface: {picked_surf_name}")
                    } else {
                        "1. Surface: Click in viewport or pick below".to_owned()
                    };
                    ui.label(
                        egui::RichText::new(s_txt)
                            .font(text_font(10.5))
                            .color(if picked_surf.is_some() {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            }),
                    );
                    if picked_surf.is_some() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderPillButton::new(icons::X)
                                .accent(ShredderAccent::Red)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                wb.push_action(SurfaceAction::SetDatumCurveSurface(None));
                            }
                        });
                    }
                });
                if !datum_pick_lists.0.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for (ent, name) in datum_pick_lists.0 {
                            let is_sel = picked_surf == Some(*ent);
                            if ShredderPillButton::new(name)
                                .accent(if is_sel {
                                    ShredderAccent::Green
                                } else {
                                    ShredderAccent::Blue
                                })
                                .height(22.0)
                                .selected(is_sel)
                                .show(ui)
                                .clicked()
                            {
                                wb.push_action(SurfaceAction::SetDatumCurveSurface(Some(*ent)));
                            }
                        }
                    });
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let p_txt = if picked_plane.is_some() {
                        format!("2. Datum Plane: {picked_plane_name}")
                    } else {
                        "2. Datum Plane: Click in viewport or pick below".to_owned()
                    };
                    ui.label(
                        egui::RichText::new(p_txt)
                            .font(text_font(10.5))
                            .color(if picked_plane.is_some() {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            }),
                    );
                    if picked_plane.is_some() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ShredderPillButton::new(icons::X)
                                .accent(ShredderAccent::Red)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                wb.push_action(SurfaceAction::SetDatumCurvePlane(None));
                            }
                        });
                    }
                });
                if !datum_pick_lists.1.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for (ent, name) in datum_pick_lists.1 {
                            let is_sel = picked_plane == Some(*ent);
                            if ShredderPillButton::new(name)
                                .accent(if is_sel {
                                    ShredderAccent::Green
                                } else {
                                    ShredderAccent::Magenta
                                })
                                .height(22.0)
                                .selected(is_sel)
                                .show(ui)
                                .clicked()
                            {
                                wb.push_action(SurfaceAction::SetDatumCurvePlane(Some(*ent)));
                            }
                        }
                    });
                } else {
                    ui.label(
                        egui::RichText::new("Create a Datum Plane in Sketch Mode first.")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                }

                if picked_surf.is_some() && picked_plane.is_some() {
                    ui.add_space(6.0);
                    let res_col = if preview_count > 0 {
                        pal.accent_green
                    } else {
                        pal.text_muted
                    };
                    let res_txt = if preview_count > 0 {
                        format!("Found {preview_count} intersection curve(s) · Click Confirm to create Sketch.")
                    } else {
                        "Datum Plane does not intersect the selected Surface.".to_owned()
                    };
                    ui.label(egui::RichText::new(res_txt).font(text_font(10.0)).color(res_col));
                }
            }
            SurfaceToolKind::SplitStitchHeal => {
                let mut sub_idx = match wb.split_stitch_mode {
                    SplitStitchSubMode::Split => 0usize,
                    SplitStitchSubMode::StitchHeal => 1usize,
                };
                if ShredderSegmentedControl::new(&mut sub_idx, &["Split Surface", "Stitch & Heal"])
                    .show(ui)
                    .changed()
                {
                    wb.split_stitch_mode = SplitStitchSubMode::ALL[sub_idx.min(1)];
                    wb.hovered_edge = None;
                    wb.hovered_edge_screen = None;
                }
                ui.add_space(6.0);
                match wb.split_stitch_mode {
                    SplitStitchSubMode::Split => {
                        let s1 = if wb.split_target.is_some() {
                            "Target Surface: Picked"
                        } else {
                            "1. Click Target Surface"
                        };
                        let s2 = if wb.split_cutter.is_some() {
                            "Cutter: Picked (Ready!)"
                        } else {
                            "2. Click Cutting Surface, Plane, or Sketch Curve"
                        };
                        ui.label(egui::RichText::new(s1).font(text_font(10.5)).color(pal.text_primary));
                        ui.label(egui::RichText::new(s2).font(text_font(10.5)).color(pal.text_muted));
                    }
                    SplitStitchSubMode::StitchHeal => {
                        let e1 = wb
                            .stitch_first
                            .as_ref()
                            .map(|(_, _, l)| format!("Edge 1: {l}"))
                            .unwrap_or_else(|| "1. Pick any surface or SuperSurface/Split edge".to_owned());
                        let e2 = wb
                            .stitch_second
                            .as_ref()
                            .map(|(_, _, l)| format!("Edge 2: {l}"))
                            .unwrap_or_else(|| "2. Pick nearby edge on 2nd surface".to_owned());
                        ui.label(egui::RichText::new(e1).font(text_font(10.5)).color(pal.text_primary));
                        ui.label(egui::RichText::new(e2).font(text_font(10.5)).color(pal.text_muted));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Smooth G1 Blend")
                                    .font(text_font(11.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ShredderSwitch::new(&mut wb.stitch_smooth_g1).size(26.0).show(ui);
                            });
                        });
                    }
                }
            }
            SurfaceToolKind::Select => {}
            }
        }

        ui.add_space(8.0);
        shredder_divider(ui);
        ui.add_space(6.0);
    }

    // 2. Selected NURBS Surface Properties (Edit CVs, Boundary Lock, Make Editable, Continuity, Live Params)
    //    Shown when editing a selected surface or inside Freedom CV edit (not appended below creation tools!)
    let show_selected_props = !in_surface_mode || !in_active_tool || wb.freedom_edit.is_some();
    if show_selected_props && let Some(ref mut view) = selected_surface {
        ui.label(
            egui::RichText::new(format!(
                "SURFACE · {}",
                view.data.recipe.kind_label().to_uppercase()
            ))
            .font(text_font(11.0))
            .color(pal.text_muted),
        );
        ui.label(
            egui::RichText::new(format!(
                "{} · Deg {}×{} · {}×{} CVs",
                view.name,
                view.data.nurbs.degree_u,
                view.data.nurbs.degree_v,
                view.data.nurbs.num_u(),
                view.data.nurbs.num_v()
            ))
            .font(text_font(10.5))
            .color(pal.text_subtle),
        );
        ui.add_space(6.0);

        let ent = view.entity;
        let is_editing_this = wb
            .freedom_edit
            .as_ref()
            .is_some_and(|s| s.entity == ent);

        // Explicit Edit CVs entry button for Freedom NURBS & Stitched surfaces
        if !view.data.recipe.is_parametric() {
            if is_editing_this {
                ui.horizontal(|ui| {
                    if ShredderPillButton::new("Confirm CVs")
                        .icon(icons::CHECK)
                        .accent(ShredderAccent::Green)
                        .height(30.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::ConfirmFreedomEdit);
                    }
                    if ShredderPillButton::new("Cancel")
                        .icon(icons::X)
                        .accent(ShredderAccent::Red)
                        .height(30.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::CancelFreedomEdit);
                    }
                });
            } else if ShredderPillButton::new("Edit CVs")
                .icon(icons::POLYGON)
                .accent(ShredderAccent::Magenta)
                .height(32.0)
                .show(ui)
                .on_hover_text("Reveal control points, Snapping, Box Select, Edge Extrude & 3D Move Gizmo")
                .clicked()
            {
                wb.push_action(SurfaceAction::EnterFreedomEdit(ent));
            }
            ui.add_space(6.0);
        }

        // Auto-Smooth toggle
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Auto-Smooth")
                    .font(text_font(11.0))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ShredderSwitch::new(&mut view.data.auto_smooth)
                    .size(26.0)
                    .show(ui)
                    .changed()
                {
                    *view.modified = true;
                }
            });
        });

        let mut recipe_edit = view.data.recipe.clone();
        let mut recipe_changed = false;
        let is_trimmed = view.data.exact_eval.is_some();

        match &mut recipe_edit {
            SurfaceRecipe::FreedomNurbs {
                boundary_lock,
                tangent_ring_lock,
                vertex_creases,
                edge_creases,
            } => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Boundary Lock")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(boundary_lock).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Lock Tangent Ring")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(tangent_ring_lock)
                            .size(26.0)
                            .show(ui)
                            .changed()
                        {
                            recipe_changed = true;
                        }
                    });
                });
                if !vertex_creases.is_empty() || !edge_creases.is_empty() {
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Active Creases: {} vertex · {} edge (adjust inside Edit CVs)",
                            vertex_creases.len(),
                            edge_creases.len()
                        ))
                        .font(text_font(9.5))
                        .color(pal.text_subtle),
                    );
                }
                if is_trimmed && *boundary_lock {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("Trimmed outer boundary & supporting CVs locked intact.")
                            .font(text_font(9.5))
                            .color(pal.text_subtle),
                    );
                }
            }
            SurfaceRecipe::Blend {
                edge_a,
                edge_b,
                align,
                tension,
                bulge,
            } => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                render_inline_edge_gn_row(ui, "Edge 1", edge_a, 0, ent, wb);
                render_inline_edge_gn_row(ui, "Edge 2", edge_b, 1, ent, wb);
                ui.add_space(4.0);
                if ShredderNumberField::new(tension)
                    .prefix("Tension")
                    .unit("")
                    .range(0.2, 2.2)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(bulge)
                    .prefix("Bulge")
                    .unit("")
                    .range(0.3, 2.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
            }
            SurfaceRecipe::SuperSurface {
                edges,
                guide_rails,
                guide_rail_influences,
                align,
                fairness,
                flatness,
                ..
            } => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                for (i, eb) in edges.iter().enumerate() {
                    render_inline_edge_gn_row(ui, &format!("Edge {}", i + 1), eb, i, ent, wb);
                }
                if !guide_rails.is_empty() {
                    if guide_rail_influences.len() < guide_rails.len() {
                        guide_rail_influences.resize(guide_rails.len(), 1.0);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("GUIDE RAIL INFLUENCE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    for (ri, inf) in guide_rail_influences
                        .iter_mut()
                        .take(guide_rails.len())
                        .enumerate()
                    {
                        let mut inf_pct = (*inf * 100.0).clamp(0.0, 100.0);
                        if ShredderNumberField::new(&mut inf_pct)
                            .prefix(&format!("Rail {}", ri + 1))
                            .unit("%")
                            .range(0.0, 100.0)
                            .speed(1.0)
                            .decimals(0)
                            .height(24.0)
                            .show(ui)
                            .on_hover_text("0% ignores rail · 100% touches rail smoothly & exactly")
                            .changed()
                        {
                            *inf = (inf_pct / 100.0).clamp(0.0, 1.0);
                            recipe_changed = true;
                        }
                    }
                }
                ui.add_space(4.0);
                let mut fair_pct = *fairness * 100.0;
                if ShredderNumberField::new(&mut fair_pct)
                    .prefix("Fairness")
                    .unit("%")
                    .range(10.0, 150.0)
                    .speed(0.5)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *fairness = (fair_pct / 100.0).clamp(0.1, 1.5);
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                let mut flat_pct = *flatness * 100.0;
                if ShredderNumberField::new(&mut flat_pct)
                    .prefix("Flatness")
                    .unit("%")
                    .range(0.0, 100.0)
                    .speed(0.5)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *flatness = (flat_pct / 100.0).clamp(0.0, 1.0);
                    recipe_changed = true;
                }
            }
            SurfaceRecipe::Fill {
                edges,
                guide_rails,
                guide_rail_influences,
                degree,
                nb_pts_on_cur,
                nb_iter,
                anisotropy,
                align,
                ..
            } => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                for (i, eb) in edges.iter().enumerate() {
                    render_inline_edge_gn_row(ui, &format!("Edge {}", i + 1), eb, i, ent, wb);
                }
                if !guide_rails.is_empty() {
                    if guide_rail_influences.len() < guide_rails.len() {
                        guide_rail_influences.resize(guide_rails.len(), 1.0);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("GUIDE RAIL INFLUENCE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    for (ri, inf) in guide_rail_influences
                        .iter_mut()
                        .take(guide_rails.len())
                        .enumerate()
                    {
                        let mut inf_pct = (*inf * 100.0).clamp(0.0, 100.0);
                        if ShredderNumberField::new(&mut inf_pct)
                            .prefix(&format!("Rail {}", ri + 1))
                            .unit("%")
                            .range(0.0, 100.0)
                            .speed(1.0)
                            .decimals(0)
                            .height(24.0)
                            .show(ui)
                            .on_hover_text("0% ignores rail · 100% touches rail smoothly & exactly")
                            .changed()
                        {
                            *inf = (inf_pct / 100.0).clamp(0.0, 1.0);
                            recipe_changed = true;
                        }
                    }
                }
                ui.add_space(4.0);
                let mut deg_f = *degree as f32;
                if ShredderNumberField::new(&mut deg_f)
                    .prefix("Degree")
                    .unit("")
                    .range(2.0, 5.0)
                    .speed(0.1)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *degree = deg_f.round().clamp(2.0, 5.0) as u8;
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                let mut pts_f = *nb_pts_on_cur as f32;
                if ShredderNumberField::new(&mut pts_f)
                    .prefix("Pts / Curve")
                    .unit("")
                    .range(16.0, 48.0)
                    .speed(0.5)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *nb_pts_on_cur = pts_f.round().clamp(16.0, 48.0) as u8;
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                let mut iter_f = *nb_iter as f32;
                if ShredderNumberField::new(&mut iter_f)
                    .prefix("Iterations")
                    .unit("")
                    .range(2.0, 8.0)
                    .speed(0.1)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *nb_iter = iter_f.round().clamp(2.0, 8.0) as u8;
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Anisotropy")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(anisotropy).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
            }
            SurfaceRecipe::Grid {
                edges,
                v_edges,
                guide_rails,
                guide_rail_influences,
                align,
                network_mode,
                loft_style,
                param_mode,
                crown,
                tension,
                fairness,
                ..
            } => {
                ui.add_space(4.0);
                let mut mode_idx = match *network_mode {
                    GordonNetworkMode::Auto => 0,
                    GordonNetworkMode::UvNetwork => 1,
                    GordonNetworkMode::DomeCap => 2,
                };
                if ShredderSegmentedControl::new(&mut mode_idx, &["Auto", "U×V Net", "Dome Cap"])
                    .show(ui)
                    .changed()
                {
                    *network_mode = match mode_idx {
                        1 => GordonNetworkMode::UvNetwork,
                        2 => GordonNetworkMode::DomeCap,
                        _ => GordonNetworkMode::Auto,
                    };
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                let mut loft_idx = match *loft_style {
                    GordonLoftStyle::SmoothCubic => 0,
                    GordonLoftStyle::RuledLinear => 1,
                    GordonLoftStyle::FairSurface => 2,
                };
                if ShredderSegmentedControl::new(&mut loft_idx, &["Cubic", "Ruled", "Fair"])
                    .show(ui)
                    .changed()
                {
                    *loft_style = match loft_idx {
                        1 => GordonLoftStyle::RuledLinear,
                        2 => GordonLoftStyle::FairSurface,
                        _ => GordonLoftStyle::SmoothCubic,
                    };
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                let mut param_idx = match *param_mode {
                    GordonParamMode::Intersection => 0,
                    GordonParamMode::UniformArc => 1,
                };
                if ShredderSegmentedControl::new(&mut param_idx, &["Intersect", "Uniform"])
                    .show(ui)
                    .changed()
                {
                    *param_mode = if param_idx == 1 {
                        GordonParamMode::UniformArc
                    } else {
                        GordonParamMode::Intersection
                    };
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(crown)
                    .prefix("Dome Crown")
                    .unit("")
                    .range(-1.5, 2.0)
                    .speed(0.02)
                    .decimals(2)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                if ShredderNumberField::new(tension)
                    .prefix("Tension")
                    .unit("")
                    .range(0.2, 2.0)
                    .speed(0.02)
                    .decimals(2)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                let mut fair_pct = *fairness * 100.0;
                if ShredderNumberField::new(&mut fair_pct)
                    .prefix("Fairness")
                    .unit("%")
                    .range(10.0, 100.0)
                    .speed(0.5)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    *fairness = (fair_pct / 100.0).clamp(0.1, 1.0);
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                for (i, eb) in edges.iter().enumerate() {
                    render_inline_edge_gn_row(ui, &format!("U-Side {}", i + 1), eb, i, ent, wb);
                }
                for (i, ve) in v_edges.iter().enumerate() {
                    ui.label(
                        egui::RichText::new(format!("V-Curve {}: {}", i + 1, ve.display_label))
                            .font(text_font(10.0))
                            .color(pal.text_muted),
                    );
                }
                if !guide_rails.is_empty() {
                    if guide_rail_influences.len() < guide_rails.len() {
                        guide_rail_influences.resize(guide_rails.len(), 1.0);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("GUIDE RAIL INFLUENCE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    for (ri, inf) in guide_rail_influences
                        .iter_mut()
                        .take(guide_rails.len())
                        .enumerate()
                    {
                        let mut inf_pct = (*inf * 100.0).clamp(0.0, 100.0);
                        if ShredderNumberField::new(&mut inf_pct)
                            .prefix(&format!("Rail {}", ri + 1))
                            .unit("%")
                            .range(0.0, 100.0)
                            .speed(1.0)
                            .decimals(0)
                            .height(24.0)
                            .show(ui)
                            .on_hover_text("0% ignores rail · 100% touches rail smoothly & exactly")
                            .changed()
                        {
                            *inf = (inf_pct / 100.0).clamp(0.0, 1.0);
                            recipe_changed = true;
                        }
                    }
                }
            }
            SurfaceRecipe::BezierPatch {
                edges,
                attach_boundary_edges,
                degree_u,
                degree_v,
                crown,
                width,
                depth,
                eval_u,
                eval_v,
                show_control_cage,
                show_de_casteljau,
                custom_surface,
                ..
            } => {
                ui.add_space(4.0);
                let mut cu_f = (*degree_u + 1) as f32;
                if ShredderNumberField::new(&mut cu_f)
                    .prefix("U CVs")
                    .unit("")
                    .range(2.0, 8.0)
                    .speed(0.1)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .on_hover_text("Independent U control point count (2..8)")
                    .changed()
                {
                    let new_du = (cu_f.round().clamp(2.0, 8.0) as u8).saturating_sub(1);
                    if is_editing_this {
                        wb.push_action(SurfaceAction::BezierSetDegrees {
                            entity: Some(ent),
                            du: new_du,
                            dv: *degree_v,
                        });
                    } else {
                        *degree_u = new_du;
                        recipe_changed = true;
                    }
                }
                ui.add_space(3.0);
                let mut dv_cv_f = (*degree_v + 1) as f32;
                if ShredderNumberField::new(&mut dv_cv_f)
                    .prefix("V CVs")
                    .unit("")
                    .range(2.0, 8.0)
                    .speed(0.1)
                    .decimals(0)
                    .height(26.0)
                    .show(ui)
                    .on_hover_text("Independent V control point count (2..8)")
                    .changed()
                {
                    let new_dv = (dv_cv_f.round().clamp(2.0, 8.0) as u8).saturating_sub(1);
                    if is_editing_this {
                        wb.push_action(SurfaceAction::BezierSetDegrees {
                            entity: Some(ent),
                            du: *degree_u,
                            dv: new_dv,
                        });
                    } else {
                        *degree_v = new_dv;
                        recipe_changed = true;
                    }
                }
                if *attach_boundary_edges && !edges.is_empty() {
                    ui.add_space(4.0);
                    if ShredderPillButton::new("Detach Boundary Edges")
                        .icon(icons::LINK)
                        .accent(ShredderAccent::Blue)
                        .height(25.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::BezierDetachEdges(Some(ent)));
                    }
                }
                if custom_surface.is_none() {
                    ui.add_space(3.0);
                    if ShredderNumberField::new(crown)
                        .prefix("Crown")
                        .unit("m")
                        .range(-3.0, 3.0)
                        .speed(0.02)
                        .decimals(2)
                        .height(26.0)
                        .show(ui)
                        .changed()
                    {
                        recipe_changed = true;
                    }
                    if !*attach_boundary_edges || edges.is_empty() {
                        ui.add_space(3.0);
                        if ShredderNumberField::new(width)
                            .prefix("Width")
                            .unit("m")
                            .range(0.2, 20.0)
                            .speed(0.05)
                            .decimals(2)
                            .height(26.0)
                            .show(ui)
                            .changed()
                        {
                            recipe_changed = true;
                        }
                        ui.add_space(3.0);
                        if ShredderNumberField::new(depth)
                            .prefix("Depth")
                            .unit("m")
                            .range(0.2, 20.0)
                            .speed(0.05)
                            .decimals(2)
                            .height(26.0)
                            .show(ui)
                            .changed()
                        {
                            recipe_changed = true;
                        }
                    }
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(eval_u)
                    .prefix("de Casteljau u")
                    .unit("")
                    .range(0.0, 1.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(3.0);
                if ShredderNumberField::new(eval_v)
                    .prefix("de Casteljau v")
                    .unit("")
                    .range(0.0, 1.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Green Control Cage").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(show_control_cage).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("de Casteljau Slice").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(show_de_casteljau).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                if !is_editing_this {
                    ui.add_space(6.0);
                    if ShredderPillButton::new("Sculpt CVs & Creases (Live Cage)")
                        .icon(icons::POLYGON)
                        .accent(ShredderAccent::Green)
                        .height(28.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::EnterFreedomEdit(ent));
                    }
                }
                if custom_surface.is_some() && *attach_boundary_edges && !edges.is_empty() {
                    ui.add_space(4.0);
                    if ShredderPillButton::new("Reset to Boundary Edges")
                        .icon(icons::ARROW_COUNTER_CLOCKWISE)
                        .accent(ShredderAccent::Blue)
                        .height(26.0)
                        .show(ui)
                        .clicked()
                    {
                        *custom_surface = None;
                        recipe_changed = true;
                    }
                }
            }
            SurfaceRecipe::Stretch {
                edges,
                fill_style,
                align,
            } => {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("FILL STYLE (FREECAD 2–4 BOUNDARY)")
                        .font(text_font(9.5))
                        .color(pal.text_muted),
                );
                ui.add_space(3.0);
                let mut style_idx = match *fill_style {
                    StretchFillStyle::Stretch => 0,
                    StretchFillStyle::Coons => 1,
                    StretchFillStyle::Curved => 2,
                };
                let style_opts = ["Stretch", "Coons", "Curved"];
                if ShredderSegmentedControl::new(&mut style_idx, &style_opts)
                    .show(ui)
                    .changed()
                {
                    *fill_style = StretchFillStyle::ALL[style_idx.min(2)];
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                for (i, eb) in edges.iter().enumerate() {
                    render_inline_edge_gn_row(ui, &format!("Edge {}", i + 1), eb, i, ent, wb);
                }
            }
            SurfaceRecipe::MultisectionLoft {
                sections,
                guide_rails,
                guide_rail_influences,
                closed_loft,
                smooth_sections,
                align,
                ..
            } => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Smooth Cubic")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(smooth_sections).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Closed Loft")
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(closed_loft).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Align").font(text_font(11.0)).color(pal.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderSwitch::new(align).size(26.0).show(ui).changed() {
                            recipe_changed = true;
                        }
                    });
                });
                for (i, eb) in sections.iter().enumerate() {
                    render_inline_edge_gn_row(ui, &format!("Section {}", i + 1), eb, i, ent, wb);
                }
                if !guide_rails.is_empty() {
                    if guide_rail_influences.len() < guide_rails.len() {
                        guide_rail_influences.resize(guide_rails.len(), 1.0);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("GUIDE RAIL INFLUENCE")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    for (ri, inf) in guide_rail_influences
                        .iter_mut()
                        .take(guide_rails.len())
                        .enumerate()
                    {
                        let mut inf_pct = (*inf * 100.0).clamp(0.0, 100.0);
                        if ShredderNumberField::new(&mut inf_pct)
                            .prefix(&format!("Rail {}", ri + 1))
                            .unit("%")
                            .range(0.0, 100.0)
                            .speed(1.0)
                            .decimals(0)
                            .height(24.0)
                            .show(ui)
                            .on_hover_text("0% ignores rail · 100% touches rail smoothly & exactly")
                            .changed()
                        {
                            *inf = (inf_pct / 100.0).clamp(0.0, 1.0);
                            recipe_changed = true;
                        }
                    }
                }
            }
            SurfaceRecipe::Extrude {
                distance,
                draft_deg,
                twist_deg,
                crown,
                ..
            } => {
                ui.add_space(4.0);
                if ShredderNumberField::new(distance)
                    .prefix("Distance")
                    .unit("m")
                    .range(-50.0, 50.0)
                    .speed(0.02)
                    .decimals(3)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(draft_deg)
                    .prefix("Draft")
                    .unit("°")
                    .range(-45.0, 45.0)
                    .speed(0.25)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(twist_deg)
                    .prefix("Twist")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(0.5)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(crown)
                    .prefix("Crown")
                    .unit("")
                    .range(-5.0, 5.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
            }
            SurfaceRecipe::Revolve {
                angle_deg,
                radial_tension,
                ..
            } => {
                ui.add_space(4.0);
                if ShredderNumberField::new(angle_deg)
                    .prefix("Angle")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(1.0)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let dir_lbl = if *angle_deg < 0.0 {
                        "Reverse (−)"
                    } else {
                        "Forward (+)"
                    };
                    ui.label(
                        egui::RichText::new(format!("Direction: {dir_lbl}"))
                            .font(text_font(10.0))
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ShredderPillButton::new("Flip ±")
                            .accent(if *angle_deg < 0.0 {
                                ShredderAccent::Magenta
                            } else {
                                ShredderAccent::Blue
                            })
                            .height(22.0)
                            .selected(*angle_deg < 0.0)
                            .show(ui)
                            .on_hover_text("Reverse revolve angle direction (+ / -)")
                            .clicked()
                        {
                            *angle_deg = if angle_deg.abs() < 1.0 {
                                -180.0
                            } else {
                                -*angle_deg
                            };
                            recipe_changed = true;
                        }
                    });
                });
                ui.add_space(4.0);
                if ShredderNumberField::new(radial_tension)
                    .prefix("Radial Tension")
                    .unit("")
                    .range(0.4, 2.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
            }
            SurfaceRecipe::Sweep {
                scale_end,
                twist_deg,
                ..
            } => {
                ui.add_space(4.0);
                if ShredderNumberField::new(scale_end)
                    .prefix("End Scale")
                    .unit("x")
                    .range(0.1, 4.0)
                    .speed(0.01)
                    .decimals(2)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
                ui.add_space(4.0);
                if ShredderNumberField::new(twist_deg)
                    .prefix("Twist")
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(0.5)
                    .decimals(1)
                    .height(28.0)
                    .show(ui)
                    .changed()
                {
                    recipe_changed = true;
                }
            }
            SurfaceRecipe::Mirrored { plane, .. } => {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("Parametric Mirror ({})", plane.short_label()))
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
            }
            _ => {}
        }

        if recipe_changed {
            wb.push_action(SurfaceAction::UpdateSelectedRecipe {
                entity: ent,
                recipe: recipe_edit,
                label: "Edit Surface Parameter",
            });
        }

        if view.data.recipe.is_parametric() {
            ui.add_space(6.0);
            if ShredderPillButton::new("Make Editable Copy (Freedom NURBS)")
                .icon(icons::POLYGON)
                .accent(ShredderAccent::Magenta)
                .height(30.0)
                .show(ui)
                .on_hover_text("Creates an editable Freedom NURBS copy while preserving this parametric surface intact")
                .clicked()
            {
                wb.push_action(SurfaceAction::MakeSurfaceEditable {
                    entity: ent,
                    lock_boundary: true,
                });
            }
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Curvature Comb")
                    .font(text_font(11.0))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ShredderSwitch::new(&mut wb.comb.enabled)
                    .size(24.0)
                    .show(ui);
            });
        });
    }
}

fn render_inline_edge_gn_row(
    ui: &mut egui::Ui,
    prefix: &str,
    eb: &SurfaceEdgeBinding,
    idx: usize,
    ent: Entity,
    wb: &mut SurfaceWorkbenchState,
) {
    let pal = active_palette(ui.ctx());
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{prefix} · {}", eb.continuity.label()))
                .font(text_font(10.5))
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sign_lbl = if eb.tangent_sign < 0.0 { "-1" } else { "+1" };
            if ShredderPillButton::new(sign_lbl)
                .accent(if eb.tangent_sign < 0.0 {
                    ShredderAccent::Magenta
                } else {
                    ShredderAccent::White
                })
                .height(20.0)
                .selected(eb.tangent_sign < 0.0)
                .show(ui)
                .on_hover_text("Flip Gn tangent bend side (+1 / -1)")
                .clicked()
            {
                wb.push_action(SurfaceAction::FlipEdgeTangentSign {
                    edge_index: idx,
                    selected_entity: Some(ent),
                });
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for ord in [
            ContinuityOrder::G0,
            ContinuityOrder::G1,
            ContinuityOrder::G2,
            ContinuityOrder::G3,
            ContinuityOrder::G4,
            ContinuityOrder::G5,
        ] {
            let active = eb.continuity == ord;
            let acc = match ord {
                ContinuityOrder::G0 => ShredderAccent::White,
                ContinuityOrder::G1 => ShredderAccent::Blue,
                ContinuityOrder::G2 | ContinuityOrder::G3 => ShredderAccent::Magenta,
                ContinuityOrder::G4 | ContinuityOrder::G5 => ShredderAccent::Green,
            };
            if ShredderPillButton::new(ord.label())
                .accent(acc)
                .height(21.0)
                .selected(active)
                .show(ui)
                .on_hover_text(ord.description())
                .clicked()
            {
                wb.push_action(SurfaceAction::SetEdgeContinuity {
                    edge_index: idx,
                    continuity: ord,
                    selected_entity: Some(ent),
                });
            }
        }
    });
}

/// Borderless SHREDDER modal shown when curves/rails have a small gap:
/// "Points are disconnected, do you want to consider them connected?"
pub fn render_surface_gap_dialog(ctx: &egui::Context, wb: &mut SurfaceWorkbenchState) {
    let Some(gd) = wb.gap_dialog.clone() else {
        return;
    };
    let pal = active_palette(ctx);
    let mut open = true;
    ShredderDialog::new("shredder_surface_gap_dialog")
        .width(420.0)
        .title("Points Are Disconnected")
        .show(ctx, &mut open, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Points are disconnected (gap {:.4} m). Do you want to consider them connected?",
                    gd.max_gap
                ))
                .font(text_font(12.5))
                .color(pal.text_primary),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "Confirming will gently bridge the small endpoint gap and generate the surface.",
                )
                .font(text_font(10.5))
                .color(pal.text_muted),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ShredderPillButton::new("Yes, Connect")
                        .icon(icons::CHECK)
                        .accent(ShredderAccent::Green)
                        .height(36.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::ConfirmGapConsiderConnected);
                    }
                    ui.add_space(8.0);
                    if ShredderPillButton::new("Cancel")
                        .accent(ShredderAccent::White)
                        .height(36.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.push_action(SurfaceAction::CancelGapDialog);
                    }
                });
            });
        });
    if !open {
        wb.gap_dialog = None;
    }
}

/// Unified borderless SHREDDER modal for `File > Export...` (`Ctrl+E`) and Setup Mode Export:
/// supports BOTH **STEP (AP214)** AND **Mesh Export (`OBJ + MTL`, `STL`, `GLB`, `GLTF + Textures`)**.
#[allow(clippy::too_many_arguments)]
pub fn render_step_export_modal(
    ctx: &egui::Context,
    wb: &mut SurfaceWorkbenchState,
    setup_wb: Option<&mut SetupWorkbenchState>,
    selected_surface_count: usize,
    visible_surface_count: usize,
    selected_mesh_count: usize,
    visible_mesh_count: usize,
) {
    if !wb.step_modal.open {
        return;
    }
    let pal = active_palette(ctx);
    let mut open = wb.step_modal.open;
    let mut trigger_step_export: Option<(StepExportScope, StepExportUnit)> = None;
    let mut trigger_mesh_export: Option<(MeshExportFormat, StepExportScope, StepExportUnit)> = None;

    let mut is_mesh_tab = setup_wb.as_ref().is_some_and(|s| s.export_is_mesh_tab);
    let mut mesh_fmt = setup_wb
        .as_ref()
        .map(|s| s.export_mesh_format)
        .unwrap_or(MeshExportFormat::Glb);

    let title = if is_mesh_tab {
        "Export Mesh (With Textures)"
    } else {
        "Export As STEP (AP214)"
    };

    ShredderDialog::new("shredder_step_export_dialog")
        .width(460.0)
        .title(title)
        .show(ctx, &mut open, |ui| {
            // Top Mode Switcher: STEP (AP214) | Mesh (OBJ / STL / GLB / GLTF)
            if setup_wb.is_some() {
                let mut tab_idx = if is_mesh_tab { 1usize } else { 0usize };
                let tabs = ["STEP (AP214)", "Mesh (OBJ/STL/GLB/GLTF)"];
                if ShredderSegmentedControl::new(&mut tab_idx, &tabs)
                    .show(ui)
                    .changed()
                {
                    is_mesh_tab = tab_idx == 1;
                }
                ui.add_space(12.0);
            }

            if is_mesh_tab {
                ui.label(
                    egui::RichText::new("MESH FORMAT")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
                ui.add_space(4.0);
                let mut fmt_idx = MeshExportFormat::ALL
                    .iter()
                    .position(|&f| f == mesh_fmt)
                    .unwrap_or(2);
                let fmt_opts = ["OBJ + MTL", "STL", "GLB", "GLTF"];
                if ShredderSegmentedControl::new(&mut fmt_idx, &fmt_opts)
                    .show(ui)
                    .changed()
                {
                    mesh_fmt = MeshExportFormat::ALL[fmt_idx.min(MeshExportFormat::ALL.len() - 1)];
                }
                ui.add_space(12.0);
            }

            ui.label(
                egui::RichText::new(if is_mesh_tab {
                    "OBJECT SELECTION (SURFACES & MESHES)"
                } else {
                    "SURFACE SELECTION"
                })
                .font(text_font(10.5))
                .color(pal.text_muted),
            );
            ui.add_space(4.0);
            let mut scope_idx = match wb.step_modal.scope {
                StepExportScope::SelectedSurfaces => 0,
                StepExportScope::VisibleSurfaces => 1,
            };
            let sel_count = if is_mesh_tab {
                selected_surface_count + selected_mesh_count
            } else {
                selected_surface_count
            };
            let vis_count = if is_mesh_tab {
                visible_surface_count + visible_mesh_count
            } else {
                visible_surface_count
            };
            let sel_lbl = format!("Selected ({sel_count})");
            let vis_lbl = format!("Visible ({vis_count})");
            let opts = [sel_lbl.as_str(), vis_lbl.as_str()];
            if ShredderSegmentedControl::new(&mut scope_idx, &opts)
                .show(ui)
                .changed()
            {
                wb.step_modal.scope = if scope_idx == 0 {
                    StepExportScope::SelectedSurfaces
                } else {
                    StepExportScope::VisibleSurfaces
                };
            }

            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("OUTPUT UNITS")
                    .font(text_font(10.5))
                    .color(pal.text_muted),
            );
            ui.add_space(4.0);
            let mut unit_idx = match wb.step_modal.unit {
                StepExportUnit::Millimeters => 0,
                StepExportUnit::Centimeters => 1,
                StepExportUnit::Meters => 2,
            };
            let u_opts = ["Millimeters (mm)", "Centimeters (cm)", "Meters (m)"];
            if ShredderSegmentedControl::new(&mut unit_idx, &u_opts)
                .show(ui)
                .changed()
            {
                wb.step_modal.unit = match unit_idx {
                    1 => StepExportUnit::Centimeters,
                    2 => StepExportUnit::Meters,
                    _ => StepExportUnit::Millimeters,
                };
            }

            ui.add_space(10.0);
            let count = match wb.step_modal.scope {
                StepExportScope::SelectedSurfaces => sel_count,
                StepExportScope::VisibleSurfaces => vis_count,
            };
            let summary = if is_mesh_tab {
                match mesh_fmt {
                    MeshExportFormat::Obj => format!(
                        "Exports {count} object(s) as Wavefront .obj + .mtl + full PNG PBR textures ({}).",
                        wb.step_modal.unit.label()
                    ),
                    MeshExportFormat::Stl => format!(
                        "Exports {count} object(s) as binary .stl watertight triangle mesh ({}).",
                        wb.step_modal.unit.label()
                    ),
                    MeshExportFormat::Glb => format!(
                        "Exports {count} object(s) as single-file glTF 2.0 .glb with embedded PBR textures ({}).",
                        wb.step_modal.unit.label()
                    ),
                    MeshExportFormat::Gltf => format!(
                        "Exports {count} object(s) as glTF 2.0 .gltf + .bin + full PNG PBR textures ({}).",
                        wb.step_modal.unit.label()
                    ),
                }
            } else {
                format!(
                    "Exports {count} NURBS B-Spline surface(s) as ISO 10303-21 STEP AP214 ({}).",
                    wb.step_modal.unit.label()
                )
            };
            ui.label(
                egui::RichText::new(summary)
                    .font(text_font(10.5))
                    .color(pal.text_subtle),
            );

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_lbl = if is_mesh_tab {
                        format!("Export .{}", mesh_fmt.ext())
                    } else {
                        "Export .step".to_owned()
                    };
                    if ShredderPillButton::new(&btn_lbl)
                        .icon(icons::EXPORT)
                        .accent(ShredderAccent::Green)
                        .height(36.0)
                        .enabled(count > 0)
                        .show(ui)
                        .clicked()
                    {
                        if is_mesh_tab {
                            trigger_mesh_export =
                                Some((mesh_fmt, wb.step_modal.scope, wb.step_modal.unit));
                        } else {
                            trigger_step_export = Some((wb.step_modal.scope, wb.step_modal.unit));
                        }
                    }
                    ui.add_space(8.0);
                    if ShredderPillButton::new("Cancel")
                        .accent(ShredderAccent::White)
                        .height(36.0)
                        .show(ui)
                        .clicked()
                    {
                        wb.step_modal.open = false;
                    }
                });
            });
        });

    if !open {
        wb.step_modal.open = false;
    }
    if let Some(swb) = setup_wb {
        swb.export_is_mesh_tab = is_mesh_tab;
        swb.export_mesh_format = mesh_fmt;
        if let Some((format, scope, unit)) = trigger_mesh_export {
            swb.push_action(SetupAction::ExecuteMeshExport {
                format,
                scope,
                unit,
            });
        }
    }
    if let Some((scope, unit)) = trigger_step_export {
        wb.push_action(SurfaceAction::ExecuteStepExport { scope, unit });
    }
}
