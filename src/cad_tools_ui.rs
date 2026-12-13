use bevy::prelude::{Camera, Entity, GlobalTransform, Vec3};
use bevy_egui::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Margin, Pos2, Rect,
    Response, Sense, Stroke, StrokeKind, UiBuilder, pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::cad_plane::{DatumPlaneAttachMode, DatumPlaneData};
use crate::cad_sketch::{
    BezierHandleMode, ConstraintAnchor, ConstraintAxisRef, ConstraintChannel, CurvePrimitiveKind,
    CurveSegment, DistanceAxisFilter, EdgeFixTarget, EdgeTargetRef, HandleTarget, MirrorPlaneSpec,
    OffsetCornerStyle, SketchConstraintKind, SketchData, SketchPlaneSupport, SketchSolverState,
    WorkplaneKind, format_knots_list, normalize_angle_360, parse_knots_str,
};
use crate::cad_tools::{
    ActiveToolState, AxisDir, BottomToolMode, DrawShapeStage, DrawToolKind, Free3dPlane,
    SketchDraftSession, SketchPanelTab, SketchSelectionFocus, SketchSubtool, SnapKind,
    constraint_world_label_anchor, project_world_to_screen, selected_bezier_handle_world,
};
use crate::scene_objects::CadObjectAction;
use crate::viewport::world_per_pixel_at;
use crate::ui::{
    DropdownPlacement, ExpandMode, ShredderAccent, ShredderBadge, ShredderButton, ShredderCard,
    ShredderCheckbox, ShredderDropdown, ShredderNumberField, ShredderPillButton, ShredderSlider,
    ShredderSwitch, ShredderTextField, active_palette, icon_font, lerp_color, metrics,
    shredder_divider, text_font,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReorderKind {
    OpenPoint(usize),
    GroupPoint { seg_id: u64, pt_idx: usize },
}

#[derive(Clone, Copy)]
struct ReorderDragState {
    kind: ReorderKind,
    from_idx: usize,
}

#[derive(Clone, Copy)]
enum PointDropAction {
    ReorderInGroup {
        seg_id: u64,
        from_local: usize,
        to_local: usize,
    },
    InsertIntoGroup {
        target_seg_id: u64,
        pt_idx: usize,
        slot: Option<usize>,
    },
    ReplaceInGroup {
        target_seg_id: u64,
        target_local: usize,
        pt_idx: usize,
    },
    RemoveFromGroup {
        seg_id: u64,
        from_local: usize,
    },
}

/// Renders the floating Bottom Capsule Bar ONLY while actively editing / drawing a Sketch.
/// Empty/hidden in Observe Mode, idle Sketch Mode, and Datum Plane editing.
pub fn render_bottom_tool_bar(ctx: &egui::Context, bottom_rect: Rect, tool: &mut ActiveToolState) {
    if !tool.in_edit_workspace() || tool.sketch_draft.is_none() {
        return;
    }

    let subtool = tool
        .sketch_draft
        .as_ref()
        .map(|s| s.subtool)
        .unwrap_or(SketchSubtool::Draw);

    let btn_h = (bottom_rect.height() - 12.0).clamp(28.0, 38.0);
    let gap = ((bottom_rect.width() - 48.0 - btn_h * 4.0) / 3.0).clamp(12.0, btn_h * 1.15);
    let total_idle_w = btn_h * 4.0 + gap * 3.0;
    let lead = ((bottom_rect.width() - total_idle_w) * 0.5).max(14.0);

    egui::Area::new(Id::new("shredder_bottom_bar_content"))
        .order(egui::Order::Middle)
        .fixed_pos(bottom_rect.min)
        .show(ctx, |ui| {
            ui.set_min_size(bottom_rect.size());
            ui.set_max_size(bottom_rect.size());
            ui.allocate_ui_with_layout(
                bottom_rect.size(),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(lead);
                    ui.spacing_mut().item_spacing.x = gap;

                    if ShredderButton::new(icons::CURSOR, "Select")
                        .accent(ShredderAccent::Blue)
                        .active(subtool == SketchSubtool::Select)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Select & Edit Points, Groups, & Handles (Tab in Sketch)")
                        .show(ui)
                        .clicked()
                        && let Some(ref mut sk) = tool.sketch_draft
                    {
                        sk.finish_draw_stroke();
                        sk.subtool = SketchSubtool::Select;
                        sk.panel_tab = SketchPanelTab::Geometry;
                    }

                    if ShredderButton::new(icons::PEN_NIB, "Draw")
                        .accent(ShredderAccent::Blue)
                        .active(subtool == SketchSubtool::Draw)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Draw Sketch Points & Curviline Groups")
                        .show(ui)
                        .clicked()
                        && let Some(ref mut sk) = tool.sketch_draft
                    {
                        sk.subtool = SketchSubtool::Draw;
                        if sk.panel_tab == SketchPanelTab::Constraints {
                            sk.panel_tab = SketchPanelTab::Tools;
                        }
                    }

                    if ShredderButton::new(icons::TEXT_T, "Text")
                        .accent(ShredderAccent::Blue)
                        .active(subtool == SketchSubtool::Text)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Sketch Text · System Fonts → SVG → Fit-Point Curves")
                        .show(ui)
                        .clicked()
                        && let Some(ref mut sk) = tool.sketch_draft
                    {
                        sk.finish_draw_stroke();
                        sk.subtool = SketchSubtool::Text;
                        sk.panel_tab = SketchPanelTab::Tools;
                        sk.text_tool.cached_sig = 0;
                    }

                    if ShredderButton::new(icons::RULER, "Ruler")
                        .accent(ShredderAccent::Blue)
                        .active(subtool == SketchSubtool::Ruler)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Constraints Ruler · 2 pts + Enter = Distance, 3 pts + Enter = Angle")
                        .show(ui)
                        .clicked()
                        && let Some(ref mut sk) = tool.sketch_draft
                    {
                        sk.finish_draw_stroke();
                        sk.subtool = SketchSubtool::Ruler;
                        sk.panel_tab = SketchPanelTab::Constraints;
                    }
                },
            );
        });
}

/// Renders the Right Floating Card context tool panel:
/// - `Create New` (`New Sketch` + `Datum Plane`) when idle (outside active edit draft)
/// - `SKETCH` (`DRAWING` or `CONSTRAINTS` panel) when editing/drawing a Sketch
/// - `DATUM PLANE` when editing/creating a Datum Plane
/// and records Undo diffs cleanly for every UI mutation/drag gesture.
pub fn render_right_tool_card(
    ctx: &egui::Context,
    right_rect: Rect,
    tool: &mut ActiveToolState,
    scene_planes: &[(String, DatumPlaneData, bool)],
    wrap_planes: &[(Entity, String)],
    wrap_surfaces: &[(Entity, String)],
) {
    if !tool.in_edit_workspace() {
        return;
    }
    if tool.sketch_draft.is_none() && tool.plane_draft.is_none() {
        if tool.wrap_session.active {
            render_wrap_right_card(ctx, right_rect, tool, wrap_planes, wrap_surfaces);
        } else {
            render_create_new_right_card(ctx, right_rect, tool);
        }
        return;
    }

    let track_undo = tool.ui_drag_checkpoint.is_some()
        || ctx.is_pointer_over_egui()
        || ctx.egui_wants_keyboard_input();
    let pre_sk_data = if track_undo {
        tool.sketch_draft.as_ref().map(|s| s.data.clone())
    } else {
        None
    };
    let pre_pl_data = if track_undo {
        tool.plane_draft.as_ref().map(|p| p.data.clone())
    } else {
        None
    };

    if tool.sketch_draft.is_some() {
        render_sketch_right_card(ctx, right_rect, tool, scene_planes);
    } else if tool.plane_draft.is_some() {
        render_plane_right_card(ctx, right_rect, tool);
    }

    if !track_undo {
        return;
    }

    let post_sk = tool.sketch_draft.as_ref().map(|s| &s.data);
    let post_pl = tool.plane_draft.as_ref().map(|p| &p.data);
    let sk_changed = post_sk.is_some() && post_sk != pre_sk_data.as_ref();
    let pl_changed = post_pl.is_some() && post_pl != pre_pl_data.as_ref();
    let pointer_down = ctx.input(|i| i.pointer.primary_down());

    if (sk_changed || pl_changed) && tool.ui_drag_checkpoint.is_none() {
        if pointer_down {
            tool.ui_drag_checkpoint = Some((pre_sk_data, pre_pl_data));
        } else {
            tool.pending_ui_undo_diff.push((
                sk_changed.then_some(pre_sk_data).flatten(),
                pl_changed.then_some(pre_pl_data).flatten(),
            ));
        }
    }
    if !pointer_down
        && let Some((chk_sk, chk_pl)) = tool.ui_drag_checkpoint.take()
    {
        let sk_diff = chk_sk.filter(|prev| tool.sketch_draft.as_ref().is_some_and(|s| &s.data != prev));
        let pl_diff = chk_pl.filter(|prev| tool.plane_draft.as_ref().is_some_and(|p| &p.data != prev));
        if sk_diff.is_some() || pl_diff.is_some() {
            tool.pending_ui_undo_diff.push((sk_diff, pl_diff));
        }
    }
}

fn render_create_new_right_card(ctx: &egui::Context, right_rect: Rect, tool: &mut ActiveToolState) {
    let pal = active_palette(ctx);
    let pad = metrics::CARD_RADIUS;
    let inner = Rect::from_min_max(
        pos2(right_rect.left() + pad, right_rect.top() + pad),
        pos2(right_rect.right() - pad, right_rect.bottom() - pad),
    );
    if inner.width() < 120.0 || inner.height() < 110.0 {
        return;
    }

    egui::Area::new(Id::new("shredder_right_create_new_card"))
        .order(egui::Order::Middle)
        .fixed_pos(inner.min)
        .default_size(inner.size())
        .constrain_to(right_rect)
        .show(ctx, |ui| {
            let content_w = inner.width().max(110.0);
            ui.set_min_size(vec2(content_w, inner.height()));
            ui.set_max_size(vec2(content_w, inner.height()));
            ui.spacing_mut().item_spacing.y = 10.0;

            ui.horizontal(|ui| {
                ui.set_width(content_w);
                ui.label(
                    egui::RichText::new("Create New")
                        .font(text_font(15.0))
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (col_rect, col_resp) =
                        ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                    if col_resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::PointingHand);
                        ui.painter().rect_filled(
                            col_rect,
                            CornerRadius::from(6.0),
                            pal.surface_hover,
                        );
                    }
                    let tint = if col_resp.hovered() {
                        pal.accent_primary
                    } else {
                        pal.text_muted
                    };
                    let g = ui.painter().layout_no_wrap(
                        icons::CARET_RIGHT.to_owned(),
                        icon_font(13.0),
                        tint,
                    );
                    ui.painter()
                        .galley(col_rect.center() - g.size() * 0.5, g, tint);
                    if col_resp.on_hover_text("Collapse Panel").clicked() {
                        tool.collapse_panel_requested = true;
                    }
                });
            });
            shredder_divider(ui);

            let new_sketch_resp = render_create_action_row(
                ui,
                content_w,
                "create_new_sketch_btn",
                icons::PEN_NIB,
                "New Sketch",
            )
            .on_hover_text("Create a new Parametric Sketch (enters Sketch Mode)");
            if new_sketch_resp.clicked() {
                tool.workspace_mode = 2;
                tool.force_new_sketch = true;
                tool.requested_sketch_subtool = Some(SketchSubtool::Draw);
                tool.switch_mode_requested = Some(BottomToolMode::Sketch);
            }

            let new_plane_resp = render_create_action_row(
                ui,
                content_w,
                "create_new_plane_btn",
                icons::PARALLELOGRAM,
                "Datum Plane",
            )
            .on_hover_text("Create a new Datum Plane (enters Sketch Mode)");
            if new_plane_resp.clicked() {
                tool.workspace_mode = 2;
                tool.switch_mode_requested = Some(BottomToolMode::Plane);
            }

            let wrap_resp = render_create_action_row(
                ui,
                content_w,
                "create_new_wrap_btn",
                icons::SPIRAL,
                "Wrap to Surface",
            )
            .on_hover_text("Wrap-Project an entire Datum Plane & its sketches smoothly onto a target surface");
            if wrap_resp.clicked() {
                tool.workspace_mode = 2;
                tool.wrap_session = crate::cad_tools::WrapProjectSession {
                    active: true,
                    preview_dirty: true,
                    ..Default::default()
                };
            }
        });
}

fn render_wrap_right_card(
    ctx: &egui::Context,
    right_rect: Rect,
    tool: &mut ActiveToolState,
    wrap_planes: &[(Entity, String)],
    wrap_surfaces: &[(Entity, String)],
) {
    let (confirmed, cancelled, collapsed) = render_card_shell(
        ctx,
        "shredder_right_wrap_card",
        right_rect,
        "WRAP TO SURFACE",
        |ui, body_rect| {
            let pal = active_palette(ctx);
            let content_w = body_rect.width();
            ui.spacing_mut().item_spacing.y = 8.0;

            ui.label(
                egui::RichText::new(
                    "Wrap-Projects a Datum Plane and all sketches hosted on it smoothly onto a target surface.",
                )
                .font(text_font(10.5))
                .color(pal.text_muted),
            );

            shredder_divider(ui);

            // 1. Source Datum Plane Picker
            ui.label(
                egui::RichText::new("SOURCE DATUM PLANE")
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            );
            if wrap_planes.is_empty() {
                ui.label(
                    egui::RichText::new("No visible Datum Planes in scene. Create a Datum Plane and sketch on it first.")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
            } else {
                let plane_labels: Vec<&str> =
                    wrap_planes.iter().map(|(_, n)| n.as_str()).collect();
                let mut cur_p_idx = tool
                    .wrap_session
                    .source_plane_entity
                    .and_then(|e| wrap_planes.iter().position(|(pe, _)| *pe == e))
                    .unwrap_or(0);
                if ShredderDropdown::new("wrap_source_plane_drop", &mut cur_p_idx, &plane_labels)
                    .width(content_w)
                    .height(34.0)
                    .show(ui)
                    .changed()
                    && let Some(&(pe, ref pname)) = wrap_planes.get(cur_p_idx)
                {
                    tool.wrap_session.source_plane_entity = Some(pe);
                    tool.wrap_session.source_plane_name = pname.clone();
                    tool.wrap_session.preview_dirty = true;
                }
            }

            // 2. Target Surface Picker
            ui.label(
                egui::RichText::new("TARGET SURFACE")
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            );
            if wrap_surfaces.is_empty() {
                ui.label(
                    egui::RichText::new("No visible Surfaces in scene. Create a Surface first.")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
            } else {
                let surf_labels: Vec<&str> =
                    wrap_surfaces.iter().map(|(_, n)| n.as_str()).collect();
                let mut cur_s_idx = tool
                    .wrap_session
                    .target_surface_entity
                    .and_then(|e| wrap_surfaces.iter().position(|(se, _)| *se == e))
                    .unwrap_or(0);
                if ShredderDropdown::new("wrap_target_surface_drop", &mut cur_s_idx, &surf_labels)
                    .width(content_w)
                    .height(34.0)
                    .show(ui)
                    .changed()
                    && let Some(&(se, ref sname)) = wrap_surfaces.get(cur_s_idx)
                {
                    tool.wrap_session.target_surface_entity = Some(se);
                    tool.wrap_session.target_surface_name = sname.clone();
                    tool.wrap_session.preview_dirty = true;
                }
                ui.label(
                    egui::RichText::new("Tip: Click any visible surface in the viewport to switch target.")
                        .font(text_font(10.0))
                        .color(pal.text_muted),
                );
            }

            shredder_divider(ui);

            // 3. Normal Offset (Inward / Flush / Outward)
            ui.label(
                egui::RichText::new("SURFACE OFFSET (IN / OUT)")
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            );
            if ShredderNumberField::new(&mut tool.wrap_session.offset)
                .prefix("Offset ")
                .unit("m")
                .range(-5.0, 5.0)
                .speed(0.005)
                .decimals(3)
                .width(content_w)
                .show(ui)
                .changed()
            {
                tool.wrap_session.preview_dirty = true;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (lbl, val) in [("In -0.05", -0.05_f32), ("Flush 0", 0.0_f32), ("Out +0.05", 0.05_f32)] {
                    let active = (tool.wrap_session.offset - val).abs() < 1e-4;
                    if ShredderPillButton::new(lbl)
                        .accent(ShredderAccent::Blue)
                        .selected(active)
                        .height(24.0)
                        .show(ui)
                        .clicked()
                    {
                        tool.wrap_session.offset = val;
                        tool.wrap_session.preview_dirty = true;
                    }
                }
            });

            shredder_divider(ui);

            let curves_n = tool.wrap_session.preview.sketch_curves.len();
            let hosted_n = tool.wrap_session.hosted_sketch_count;
            ui.label(
                egui::RichText::new(format!(
                    "Hosted Sketches: {hosted_n}  ·  Wrapped Curves: {curves_n}"
                ))
                .font(text_font(10.5))
                .color(if curves_n > 0 {
                    pal.accent_primary
                } else {
                    pal.text_muted
                }),
            );
        },
    );

    if collapsed {
        tool.collapse_panel_requested = true;
    }
    if confirmed {
        tool.wrap_session.pending_confirm = true;
    } else if cancelled {
        tool.wrap_session.pending_cancel = true;
    }
}

fn render_create_action_row(
    ui: &mut egui::Ui,
    width: f32,
    id_salt: &str,
    icon: &str,
    label: &str,
) -> Response {
    let pal = active_palette(ui.ctx());
    let row_h = 38.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(Id::new(id_salt), resp.hovered(), metrics::ANIM_DURATION);
    let bg = if resp.is_pointer_button_down_on() {
        pal.surface_pressed
    } else {
        lerp_color(pal.surface, pal.accent_primary, t * 0.85)
    };
    let fg = if t > 0.45 {
        pal.accent_fg
    } else {
        pal.text_primary
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::from(metrics::SQUIRCLE_RADIUS + 2.0), bg);

    let ig = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(15.0), fg);
    ui.painter().galley(
        pos2(rect.left() + 14.0, rect.center().y - ig.size().y * 0.5),
        ig,
        fg,
    );
    let lg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(12.5), fg);
    ui.painter().galley(
        pos2(rect.left() + 38.0, rect.center().y - lg.size().y * 0.5),
        lg,
        fg,
    );
    let pg = ui
        .painter()
        .layout_no_wrap(icons::PLUS.to_owned(), icon_font(14.0), fg);
    ui.painter().galley(
        pos2(rect.right() - 14.0 - pg.size().x, rect.center().y - pg.size().y * 0.5),
        pg,
        fg,
    );
    resp
}

fn render_card_shell<F>(
    ctx: &egui::Context,
    id_salt: &str,
    right_rect: Rect,
    title: &str,
    build_body: F,
) -> (bool, bool, bool)
where
    F: FnOnce(&mut egui::Ui, Rect),
{
    let pal = active_palette(ctx);
    let mut confirmed = false;
    let mut cancelled = false;
    let mut collapsed = false;
    let pad = metrics::CARD_RADIUS;
    let inner = Rect::from_min_max(
        pos2(right_rect.left() + pad, right_rect.top() + pad),
        pos2(right_rect.right() - pad, right_rect.bottom() - pad),
    );
    if inner.width() < 120.0 || inner.height() < 140.0 {
        return (false, false, false);
    }

    let header_h = 26.0;
    let footer_h = 44.0;
    let header_rect = Rect::from_min_size(inner.min, vec2(inner.width(), header_h));
    let footer_rect = Rect::from_min_max(
        pos2(inner.left(), (inner.bottom() - footer_h).max(inner.top() + 56.0)),
        inner.max,
    );
    let body_rect = Rect::from_min_max(
        pos2(inner.left(), header_rect.bottom() + 8.0),
        pos2(
            inner.right(),
            (footer_rect.top() - 8.0).max(header_rect.bottom() + 40.0),
        ),
    );

    egui::Area::new(Id::new(id_salt))
        .order(egui::Order::Middle)
        .fixed_pos(right_rect.min)
        .default_size(right_rect.size())
        .constrain_to(right_rect)
        .show(ctx, |ui| {
            ui.set_min_size(right_rect.size());
            ui.set_max_size(right_rect.size());

            ui.scope_builder(UiBuilder::new().max_rect(header_rect), |ui| {
                ui.set_clip_rect(header_rect);
                let title_g = ui.painter().layout_no_wrap(
                    title.to_owned(),
                    text_font(16.0),
                    pal.text_primary,
                );
                ui.painter().galley(
                    pos2(
                        header_rect.center().x - title_g.size().x * 0.5,
                        header_rect.center().y - title_g.size().y * 0.5,
                    ),
                    title_g,
                    pal.text_primary,
                );

                let col_rect = Rect::from_center_size(
                    pos2(header_rect.right() - 11.0, header_rect.center().y),
                    vec2(22.0, 22.0),
                );
                let col_resp = ui.interact(
                    col_rect,
                    Id::new((id_salt, "collapse_panel_btn")),
                    Sense::click(),
                );
                if col_resp.hovered() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                    ui.painter().rect_filled(
                        col_rect,
                        CornerRadius::from(6.0),
                        pal.surface_hover,
                    );
                }
                let col_tint = if col_resp.hovered() {
                    pal.accent_primary
                } else {
                    pal.text_muted
                };
                let col_g = ui.painter().layout_no_wrap(
                    icons::CARET_RIGHT.to_owned(),
                    icon_font(13.0),
                    col_tint,
                );
                ui.painter()
                    .galley(col_rect.center() - col_g.size() * 0.5, col_g, col_tint);
                if col_resp.on_hover_text("Collapse Panel").clicked() {
                    collapsed = true;
                }
            });

            ui.scope_builder(UiBuilder::new().max_rect(body_rect), |ui| {
                ui.set_clip_rect(body_rect);
                ui.set_min_size(body_rect.size());
                ui.set_max_size(body_rect.size());
                let scroll_w = (body_rect.width() - 8.0).max(110.0);
                egui::ScrollArea::vertical()
                    .id_salt((id_salt, "body_scroll"))
                    .max_height(body_rect.height())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(scroll_w);
                        ui.set_max_width(scroll_w);
                        let inner_rect = Rect::from_min_size(
                            body_rect.min,
                            vec2(scroll_w, body_rect.height()),
                        );
                        build_body(ui, inner_rect);
                    });
            });

            // Fixed symmetric centers ensure Confirm and Cancel NEVER shift or nudge when hovered
            ui.scope_builder(UiBuilder::new().max_rect(footer_rect), |ui| {
                ui.set_clip_rect(footer_rect);
                let btn_h = 36.0;
                let cy = footer_rect.center().y;
                let half_span = (footer_rect.width() * 0.25).clamp(44.0, 56.0);
                let confirm_slot = Rect::from_center_size(
                    pos2(footer_rect.center().x - half_span, cy),
                    vec2(btn_h, btn_h),
                );
                let cancel_slot = Rect::from_center_size(
                    pos2(footer_rect.center().x + half_span, cy),
                    vec2(btn_h, btn_h),
                );

                ui.scope_builder(UiBuilder::new().max_rect(confirm_slot), |ui| {
                    if ShredderButton::new(icons::CHECK, "Confirm")
                        .accent(ShredderAccent::Green)
                        .expand_mode(ExpandMode::FromCenter)
                        .height(btn_h)
                        .tooltip("Save Sketch / Plane")
                        .show(ui)
                        .clicked()
                    {
                        confirmed = true;
                    }
                });

                ui.scope_builder(UiBuilder::new().max_rect(cancel_slot), |ui| {
                    if ShredderButton::new(icons::X, "Cancel")
                        .accent(ShredderAccent::Blue)
                        .expand_mode(ExpandMode::FromCenter)
                        .height(btn_h)
                        .tooltip("Discard Active Draft")
                        .show(ui)
                        .clicked()
                    {
                        cancelled = true;
                    }
                });
            });
        });

    (confirmed, cancelled, collapsed)
}

fn render_sketch_right_card(
    ctx: &egui::Context,
    right_rect: Rect,
    tool: &mut ActiveToolState,
    scene_planes: &[(String, DatumPlaneData, bool)],
) {
    if tool.sketch_draft.is_none() {
        return;
    }

    let mut snap_masks = tool.snap_masks;
    let mut toast_msg: Option<(String, ShredderAccent)> = None;
    let mut align_plane_req: Option<(Vec3, Vec3, Vec3, Vec3)> = None;
    let mut restore_3d_cam_req = false;
    let has_saved_3d_cam = tool.saved_3d_camera_pose.is_some();
    let mut blend_req = false;
    let mut queued_actions: Vec<CadObjectAction> = Vec::new();

    let (confirmed, cancelled, collapsed) = render_card_shell(
        ctx,
        "shredder_right_sketch_card",
        right_rect,
        "SKETCH",
        |ui, body_rect| {
            let pal = active_palette(ctx);
            let Some(ref mut sk) = tool.sketch_draft else {
                return;
            };
            let content_w = body_rect.width();
            ui.spacing_mut().item_spacing.y = 7.0;

            // Keep tab automatically synchronized whenever subtool switches via hotkeys or code
            let subtool_sync_key = Id::new("sketch_panel_last_subtool");
            let prev_subtool = ui.ctx().data(|d| d.get_temp::<SketchSubtool>(subtool_sync_key));
            if prev_subtool != Some(sk.subtool) {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(subtool_sync_key, sk.subtool));
                match sk.subtool {
                    SketchSubtool::Ruler => sk.panel_tab = SketchPanelTab::Constraints,
                    SketchSubtool::Draw | SketchSubtool::Text => {
                        if sk.panel_tab == SketchPanelTab::Constraints {
                            sk.panel_tab = SketchPanelTab::Tools;
                        }
                    }
                    SketchSubtool::Select => {
                        if sk.panel_tab == SketchPanelTab::Constraints {
                            sk.panel_tab = SketchPanelTab::Geometry;
                        }
                    }
                }
            }

            // Compact Header: Sketch Name + quick View-to-Plane action when planar
            ShredderTextField::new(&mut sk.name)
                .placeholder("Sketch Name")
                .width(content_w)
                .show(ui);

            // 3-Tab Segmented Switcher: Tools | Geometry | Constraints
            let tab_h = 28.0_f32;
            let inset = 3.0_f32;
            let (tab_outer, _) = ui.allocate_exact_size(vec2(content_w, tab_h), Sense::hover());
            ui.painter().rect_filled(
                tab_outer,
                metrics::pill_radius(tab_h),
                pal.surface_pressed,
            );
            let seg_w = ((content_w - inset * 2.0) / 3.0).max(32.0);
            let inner_h = tab_h - inset * 2.0;
            let active_idx = match sk.panel_tab {
                SketchPanelTab::Tools => 0.0_f32,
                SketchPanelTab::Geometry => 1.0_f32,
                SketchPanelTab::Constraints => 2.0_f32,
            };
            let anim_idx = ui.ctx().animate_value_with_time(
                Id::new("sketch_panel_tab_indicator"),
                active_idx,
                metrics::ANIM_DURATION,
            );
            let ind_rect = Rect::from_min_size(
                pos2(tab_outer.left() + inset + anim_idx * seg_w, tab_outer.top() + inset),
                vec2(seg_w, inner_h),
            );
            ui.painter().rect_filled(
                ind_rect,
                metrics::pill_radius(inner_h),
                pal.accent_primary,
            );
            for (idx, (tab, lbl)) in [
                (SketchPanelTab::Tools, "Tools"),
                (SketchPanelTab::Geometry, "Geometry"),
                (SketchPanelTab::Constraints, "Constraints"),
            ]
            .into_iter()
            .enumerate()
            {
                let r = Rect::from_min_size(
                    pos2(tab_outer.left() + inset + idx as f32 * seg_w, tab_outer.top() + inset),
                    vec2(seg_w, inner_h),
                );
                let resp = ui.interact(r, Id::new(("sketch_panel_tab_seg", idx)), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let is_sel = sk.panel_tab == tab;
                let fg = if is_sel {
                    pal.accent_fg
                } else if resp.hovered() {
                    pal.text_primary
                } else {
                    pal.text_muted
                };
                let g = ui
                    .painter()
                    .layout_no_wrap(lbl.to_owned(), text_font(10.5), fg);
                ui.painter().with_clip_rect(r).galley(
                    pos2(
                        r.center().x - g.size().x * 0.5,
                        r.center().y - g.size().y * 0.5,
                    ),
                    g,
                    fg,
                );
                if resp.clicked() && !is_sel {
                    sk.panel_tab = tab;
                    if tab == SketchPanelTab::Constraints {
                        sk.finish_draw_stroke();
                        sk.subtool = SketchSubtool::Ruler;
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(subtool_sync_key, sk.subtool));
                    } else if sk.subtool == SketchSubtool::Ruler {
                        sk.subtool = if tab == SketchPanelTab::Tools {
                            SketchSubtool::Draw
                        } else {
                            SketchSubtool::Select
                        };
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(subtool_sync_key, sk.subtool));
                    }
                }
            }

            shredder_divider(ui);

            match sk.panel_tab {
                SketchPanelTab::Tools if sk.subtool == SketchSubtool::Text => {
                    ui.label(
                        egui::RichText::new("SKETCH TEXT · FONT → SVG → FIT-POINT")
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                    );
                    let te_resp = ui.add(
                        egui::TextEdit::multiline(&mut sk.text_tool.text)
                            .desired_rows(2)
                            .desired_width(content_w)
                            .hint_text("Type text to convert to fit-point curves..."),
                    );
                    if te_resp.changed() {
                        sk.text_tool.cached_sig = 0;
                    }

                    // Installed System Font Search & Picker
                    ui.label(
                        egui::RichText::new(format!(
                            "INSTALLED FONT ({})",
                            sk.text_tool.fonts.len()
                        ))
                        .font(text_font(10.5))
                        .strong()
                        .color(pal.text_muted),
                    );
                    ShredderTextField::new(&mut sk.text_tool.font_search)
                        .placeholder("Search installed system fonts...")
                        .width(content_w)
                        .show(ui);

                    let cur_font_lbl = sk
                        .text_tool
                        .fonts
                        .get(sk.text_tool.selected_font_idx)
                        .map(|f| f.display_name.as_str())
                        .unwrap_or("Built-In Vector Font");
                    ui.label(
                        egui::RichText::new(format!("Active: {cur_font_lbl}"))
                            .font(text_font(10.5))
                            .color(pal.accent_primary),
                    );

                    let q = sk.text_tool.font_search.trim().to_ascii_lowercase();
                    if !sk.text_tool.fonts.is_empty() {
                        egui::Frame::new()
                            .fill(pal.surface_pressed)
                            .corner_radius(CornerRadius::from(metrics::SQUIRCLE_RADIUS))
                            .inner_margin(Margin::same(4))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt("sketch_text_font_picker_scroll")
                                    .max_height(116.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let mut shown = 0usize;
                                        for (idx, entry) in sk.text_tool.fonts.iter().enumerate() {
                                            if !q.is_empty()
                                                && !entry
                                                    .display_name
                                                    .to_ascii_lowercase()
                                                    .contains(&q)
                                            {
                                                continue;
                                            }
                                            let is_sel = sk.text_tool.selected_font_idx == idx;
                                            let row_w = (content_w - 18.0).max(80.0);
                                            let (r, resp) = ui.allocate_exact_size(
                                                vec2(row_w, 22.0),
                                                Sense::click(),
                                            );
                                            if resp.hovered() {
                                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                            }
                                            if is_sel || resp.hovered() {
                                                ui.painter().rect_filled(
                                                    r,
                                                    CornerRadius::from(5.0),
                                                    if is_sel {
                                                        pal.accent_primary
                                                    } else {
                                                        pal.surface_hover
                                                    },
                                                );
                                            }
                                            let fg = if is_sel {
                                                pal.accent_fg
                                            } else {
                                                pal.text_primary
                                            };
                                            let g = ui.painter().layout_no_wrap(
                                                entry.display_name.clone(),
                                                text_font(11.0),
                                                fg,
                                            );
                                            ui.painter().with_clip_rect(r).galley(
                                                pos2(
                                                    r.left() + 6.0,
                                                    r.center().y - g.size().y * 0.5,
                                                ),
                                                g,
                                                fg,
                                            );
                                            if resp.clicked() {
                                                sk.text_tool.selected_font_idx = idx;
                                                sk.text_tool.cached_sig = 0;
                                            }
                                            shown += 1;
                                            if shown >= 120 {
                                                break;
                                            }
                                        }
                                        if shown == 0 {
                                            ui.label(
                                                egui::RichText::new("No matching system fonts")
                                                    .font(text_font(10.5))
                                                    .color(pal.text_muted),
                                            );
                                        }
                                    });
                            });
                    }

                    // Typography Scrubbers: Font Size, Letter Spacing, Line Height
                    if ShredderNumberField::new(&mut sk.text_tool.font_size)
                        .prefix("Size ")
                        .unit("m")
                        .range(0.05, 50.0)
                        .speed(0.02)
                        .decimals(2)
                        .width(content_w)
                        .show(ui)
                        .changed()
                    {
                        sk.text_tool.cached_sig = 0;
                    }
                    if ShredderNumberField::new(&mut sk.text_tool.letter_spacing)
                        .prefix("Spacing ")
                        .unit("")
                        .range(-2.0, 5.0)
                        .speed(0.02)
                        .decimals(2)
                        .width(content_w)
                        .show(ui)
                        .changed()
                    {
                        sk.text_tool.cached_sig = 0;
                    }
                    if ShredderNumberField::new(&mut sk.text_tool.line_height)
                        .prefix("Line H ")
                        .unit("×")
                        .range(0.5, 4.0)
                        .speed(0.02)
                        .decimals(2)
                        .width(content_w)
                        .show(ui)
                        .changed()
                    {
                        sk.text_tool.cached_sig = 0;
                    }

                    let half_w = ((content_w - 6.0) * 0.5).max(60.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ShredderNumberField::new(&mut sk.text_tool.offset_uv[0])
                            .prefix("U ")
                            .unit("")
                            .range(-500.0, 500.0)
                            .speed(0.02)
                            .decimals(2)
                            .width(half_w)
                            .show(ui)
                            .changed()
                        {
                            sk.text_tool.cached_sig = 0;
                        }
                        if ShredderNumberField::new(&mut sk.text_tool.offset_uv[1])
                            .prefix("V ")
                            .unit("")
                            .range(-500.0, 500.0)
                            .speed(0.02)
                            .decimals(2)
                            .width(half_w)
                            .show(ui)
                            .changed()
                        {
                            sk.text_tool.cached_sig = 0;
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "SVG Contours: {}  ·  Click plane in viewport to place",
                            sk.text_tool.last_subpath_count
                        ))
                        .font(text_font(10.0))
                        .color(pal.text_muted),
                    );

                    shredder_divider(ui);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ShredderPillButton::new("Convert to Sketch")
                            .icon(icons::SPARKLE)
                            .accent(ShredderAccent::Green)
                            .selected(true)
                            .height(30.0)
                            .show(ui)
                            .clicked()
                        {
                            sk.text_tool.pending_commit = true;
                        }
                        if ShredderPillButton::new("Draw")
                            .icon(icons::PEN_NIB)
                            .accent(ShredderAccent::Blue)
                            .height(30.0)
                            .show(ui)
                            .clicked()
                        {
                            sk.subtool = SketchSubtool::Draw;
                        }
                    });
                }
                SketchPanelTab::Tools => {
                    // 1. Draw Shape Tool Selector
                    ui.label(
                        egui::RichText::new("DRAW TOOL")
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for &dt in DrawToolKind::ALL {
                            if ShredderPillButton::new(dt.label())
                                .accent(ShredderAccent::Blue)
                                .selected(sk.subtool == SketchSubtool::Draw && sk.draw_tool == dt)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                // Preserve active polyline tail when smoothly switching Polyline -> Tangent Arc
                                let keep_chain = dt == DrawToolKind::TangentArc
                                    && sk.draw_tool == DrawToolKind::Polyline
                                    && sk.active_draw_tangent().is_some();
                                if keep_chain {
                                    sk.draw_shape_stage = None;
                                    sk.draw_axis_lock = None;
                                    sk.draw_ortho_inferred = None;
                                    sk.draw_numeric_buf.clear();
                                    sk.hovered_corner = None;
                                } else {
                                    sk.finish_draw_stroke();
                                }
                                sk.draw_tool = dt;
                                sk.subtool = SketchSubtool::Draw;
                                ui.ctx()
                                    .data_mut(|d| d.insert_temp(subtool_sync_key, sk.subtool));
                            }
                        }
                    });
                    if sk.draw_tool == DrawToolKind::Points {
                        ui.label(
                            egui::RichText::new("Click to place ungrouped Open Points")
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::TangentArc {
                        let hint = if sk.active_draw_tangent().is_some() {
                            "Click endpoint for G1 Tangent Arc (or Esc for 3-pt Arc)"
                        } else {
                            "Click Start → End → Bulge (or switch from Curviline for G1 Tangent)"
                        };
                        ui.label(
                            egui::RichText::new(hint)
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::Fillet {
                        ShredderNumberField::new(&mut sk.fillet_radius)
                            .prefix("Radius ")
                            .unit("")
                            .range(0.005, 200.0)
                            .speed(0.01)
                            .decimals(3)
                            .width(content_w)
                            .height(26.0)
                            .show(ui);
                        ui.label(
                            egui::RichText::new("Hover a curviline corner & click (or type radius + Enter)")
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::Chamfer {
                        ShredderNumberField::new(&mut sk.chamfer_distance)
                            .prefix("Dist ")
                            .unit("")
                            .range(0.005, 200.0)
                            .speed(0.01)
                            .decimals(3)
                            .width(content_w)
                            .height(26.0)
                            .show(ui);
                        ui.label(
                            egui::RichText::new("Hover a curviline corner & click (or type dist + Enter)")
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::Split {
                        ui.label(
                            egui::RichText::new(
                                "Click any curve/line to cut · Snaps 50% Mid · Type % + Enter",
                            )
                            .font(text_font(10.5))
                            .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::CircleEllipse {
                        ui.label(
                            egui::RichText::new(
                                "Click Midpoint → Point 1 → Point 2 (90° L-radii · Equal = Circle · Enter for Circle)",
                            )
                            .font(text_font(10.5))
                            .color(pal.text_muted),
                        );
                    }
                    if sk.draw_tool == DrawToolKind::Polygon {
                        let mut sides_f = sk.polygon_sides as f32;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let field_w = (content_w - 92.0).max(56.0);
                            if ShredderPillButton::new("-")
                                .accent(ShredderAccent::Blue)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                sk.polygon_sides = sk.polygon_sides.saturating_sub(1).max(3);
                            }
                            if ShredderNumberField::new(&mut sides_f)
                                .prefix("Sides ")
                                .unit("")
                                .range(3.0, 64.0)
                                .speed(0.12)
                                .decimals(0)
                                .width(field_w)
                                .height(24.0)
                                .show(ui)
                                .changed()
                            {
                                sk.polygon_sides = (sides_f.round() as usize).clamp(3, 64);
                            }
                            if ShredderPillButton::new("+")
                                .accent(ShredderAccent::Blue)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                sk.polygon_sides = (sk.polygon_sides + 1).min(64);
                            }
                        });
                        ShredderCheckbox::new(&mut sk.regular_polygon, "Regular (Interior Angles)")
                            .box_size(16.0)
                            .show(ui)
                            .on_hover_text(
                                "Automatically apply equal sides & interior angles to keep polygon regular",
                            );
                    }
                    if let Some(ref st) = sk.draw_shape_stage {
                        let step_hint = match st {
                            DrawShapeStage::CircleRadius1 { .. } => {
                                "Click Point 1 (Radius 1) · or type R1, R2 + Enter"
                            }
                            DrawShapeStage::CircleRadius2 { .. } => {
                                "Click Point 2 (90° Radius 2 · Shift/Enter = Circle)"
                            }
                            DrawShapeStage::PolygonRadius { sides, .. } => {
                                if *sides == 3 {
                                    "Click First Triangle Vertex"
                                } else {
                                    "Click First Polygon Vertex"
                                }
                            }
                            DrawShapeStage::Arc3PtEnd { .. } => "Click 3-Point Arc End",
                            DrawShapeStage::Arc3PtBulge { .. } => "Click Arc Bulge / Midpoint",
                            DrawShapeStage::TangentArcEnd { .. } => "Click Tangent Arc End",
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(step_hint)
                                    .font(text_font(10.5))
                                    .color(pal.accent_primary),
                            );
                            if ShredderPillButton::new("Cancel")
                                .accent(ShredderAccent::Red)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                sk.finish_draw_stroke();
                            }
                        });
                    }

                    if sk.data.support.frame().is_none() {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new("3D PLANE")
                                    .font(text_font(10.0))
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            for plane in Free3dPlane::ALL {
                                if ShredderPillButton::new(plane.label())
                                    .accent(plane.accent())
                                    .selected(sk.free_3d_plane == plane)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    sk.free_3d_plane = plane;
                                    sk.draw_axis_lock = None;
                                }
                            }
                        });
                        ui.label(
                            egui::RichText::new("Tab plane · X/Y/Z axis · Type L or L, angle")
                                .font(text_font(10.0))
                                .color(pal.text_muted),
                        );
                    }

                    shredder_divider(ui);

                    // 2. Workplane & Alignment
                    ui.label(
                        egui::RichText::new("WORKPLANE")
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                    );
                    let mut drop_idx = sk.data.support.dropdown_index();
                    let prev_idx = drop_idx;
                    let _ = ui.allocate_ui_with_layout(
                        vec2(content_w, 34.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let drop_w = (content_w - 34.0 - 8.0).max(96.0);
                            ShredderDropdown::new(
                                "sketch_support_plane_drop",
                                &mut drop_idx,
                                SketchPlaneSupport::dropdown_labels(),
                            )
                            .width(drop_w)
                            .height(34.0)
                            .placement(DropdownPlacement::Below)
                            .show(ui);

                            if ShredderButton::new(icons::EYEDROPPER, "Pick")
                                .accent(ShredderAccent::Blue)
                                .selected(sk.eyedropper_active)
                                .active(sk.eyedropper_active)
                                .height(34.0)
                                .expand_mode(ExpandMode::FromCenter)
                                .clamp_right(true)
                                .tooltip(
                                    "Eyedropper · Click any Datum Plane or Face to attach sketch",
                                )
                                .show(ui)
                                .clicked()
                            {
                                sk.eyedropper_active = !sk.eyedropper_active;
                            }
                        },
                    );

                    if drop_idx != prev_idx {
                        match drop_idx {
                            0 => sk.data.support = SketchPlaneSupport::None3D,
                            1 => sk.data.support = SketchPlaneSupport::XY,
                            2 => sk.data.support = SketchPlaneSupport::YZ,
                            3 => sk.data.support = SketchPlaneSupport::XZ,
                            4 => {
                                if let Some((pname, pdata, _)) = scene_planes
                                    .iter()
                                    .find(|(_, _, sel)| *sel)
                                    .or_else(|| scene_planes.first())
                                {
                                    let (o, u, v, n) = pdata.world_axes();
                                    sk.data.support = SketchPlaneSupport::CustomPlane {
                                        plane_name: pname.clone(),
                                        origin: o.to_array(),
                                        u_axis: u.to_array(),
                                        v_axis: v.to_array(),
                                        normal: n.to_array(),
                                        plane_uid: (pdata.uid != 0).then_some(pdata.uid),
                                        dependent: true,
                                    };
                                    sk.data.project_all_points();
                                    align_plane_req = Some((o, u, v, n));
                                } else {
                                    sk.eyedropper_active = true;
                                    toast_msg = Some((
                                        "Click a Datum Plane or Face in 3D".to_owned(),
                                        ShredderAccent::Blue,
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }

                    if matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. })
                        || sk.eyedropper_active
                    {
                        let badge_lbl = if sk.eyedropper_active {
                            "Click Surface / Plane in 3D...".to_owned()
                        } else {
                            sk.data.support.display_name()
                        };
                        ShredderBadge::new(&badge_lbl)
                            .icon(icons::PARALLELOGRAM)
                            .accent(if sk.eyedropper_active {
                                ShredderAccent::Green
                            } else {
                                ShredderAccent::Blue
                            })
                            .show(ui);
                    }

                    // FreeCAD Sketcher Workbench Controls: Align Normal / Restore 3D, Auto-Constraints, Local Plane Grid
                    if !sk.eyedropper_active
                        && let Some(frame) = sk.data.support.frame()
                    {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                            if let SketchPlaneSupport::CustomPlane {
                                plane_uid,
                                dependent,
                                ..
                            } = &mut sk.data.support
                                && plane_uid.is_some()
                            {
                                let (dep_lbl, dep_icon, dep_acc) = if *dependent {
                                    ("Dependent", icons::LINK, ShredderAccent::Green)
                                } else {
                                    ("Independent", icons::LINK_BREAK, ShredderAccent::Blue)
                                };
                                if ShredderPillButton::new(dep_lbl)
                                    .icon(dep_icon)
                                    .accent(dep_acc)
                                    .selected(*dependent)
                                    .height(22.0)
                                    .show(ui)
                                    .on_hover_text(
                                        "Dependent follows the parent Datum Plane automatically; Independent copies its own local plane",
                                    )
                                    .clicked()
                                {
                                    *dependent = !*dependent;
                                }
                            }
                            if ShredderPillButton::new("Align Plane")
                                .icon(icons::CUBE_FOCUS)
                                .accent(ShredderAccent::Blue)
                                .height(22.0)
                                .show(ui)
                                .on_hover_text("Align orthographic camera perpendicular to plane (N)")
                                .clicked()
                            {
                                align_plane_req = Some(frame);
                            }
                            if has_saved_3d_cam
                                && ShredderPillButton::new("3D View")
                                    .icon(icons::CUBE)
                                    .accent(ShredderAccent::Green)
                                    .height(22.0)
                                    .show(ui)
                                    .on_hover_text("Return to previous 3D orbit view (N)")
                                    .clicked()
                            {
                                restore_3d_cam_req = true;
                            }
                            if ShredderPillButton::new("Auto H/V/⊥")
                                .accent(if sk.auto_constraints {
                                    ShredderAccent::Green
                                } else {
                                    ShredderAccent::Blue
                                })
                                .selected(sk.auto_constraints)
                                .height(22.0)
                                .show(ui)
                                .on_hover_text(
                                    "FreeCAD-style Auto-Constraints: automatically apply Horizontal, Vertical, Perpendicular, and Origin constraints while drawing",
                                )
                                .clicked()
                            {
                                sk.auto_constraints = !sk.auto_constraints;
                            }
                            if ShredderPillButton::new("Grid")
                                .icon(icons::GRID_FOUR)
                                .accent(ShredderAccent::Blue)
                                .selected(sk.plane_grid_visible)
                                .height(22.0)
                                .show(ui)
                                .on_hover_text("Toggle local (U, V) datum gridlines (off by default — grid snapping is active only while visible)")
                                .clicked()
                            {
                                sk.plane_grid_visible = !sk.plane_grid_visible;
                            }
                        });
                    }

                    shredder_divider(ui);

                    // 3. Collapsible Snap Settings with All / None quick pills
                    ui.horizontal(|ui| {
                        ui.set_width(content_w);
                        let caret = if sk.snap_section_open {
                            icons::CARET_DOWN
                        } else {
                            icons::CARET_RIGHT
                        };
                        let (hdr_rect, hdr_resp) =
                            ui.allocate_exact_size(vec2(84.0, 22.0), Sense::click());
                        if hdr_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let hdr_col = if hdr_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_muted
                        };
                        let cg = ui
                            .painter()
                            .layout_no_wrap(caret.to_owned(), icon_font(11.0), hdr_col);
                        ui.painter().galley(
                            pos2(hdr_rect.left(), hdr_rect.center().y - cg.size().y * 0.5),
                            cg,
                            hdr_col,
                        );
                        let lg = ui.painter().layout_no_wrap(
                            "SNAP".to_owned(),
                            text_font(10.5),
                            hdr_col,
                        );
                        ui.painter().galley(
                            pos2(hdr_rect.left() + 15.0, hdr_rect.center().y - lg.size().y * 0.5),
                            lg,
                            hdr_col,
                        );
                        if hdr_resp.clicked() {
                            sk.snap_section_open = !sk.snap_section_open;
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if ShredderPillButton::new("None")
                                .accent(ShredderAccent::Blue)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                snap_masks.vertex = false;
                                snap_masks.mesh_vertex = false;
                                snap_masks.midpoint = false;
                                snap_masks.intersect = false;
                                snap_masks.edge = false;
                                snap_masks.surface = false;
                                snap_masks.grid = false;
                                snap_masks.axes = false;
                            }
                            if ShredderPillButton::new("All")
                                .accent(ShredderAccent::Blue)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                snap_masks.vertex = true;
                                snap_masks.mesh_vertex = true;
                                snap_masks.midpoint = true;
                                snap_masks.intersect = true;
                                snap_masks.edge = true;
                                snap_masks.surface = true;
                                snap_masks.grid = true;
                                snap_masks.axes = true;
                            }
                        });
                    });

                    if sk.snap_section_open {
                        let col_w = ((content_w - 6.0) * 0.5).floor().max(72.0);
                        egui::Grid::new("sketch_snap_checks_grid")
                            .num_columns(2)
                            .spacing(vec2(6.0, 4.0))
                            .min_col_width(col_w)
                            .show(ui, |ui| {
                                ShredderCheckbox::new(&mut snap_masks.vertex, "Vertex")
                                    .box_size(16.0)
                                    .show(ui);
                                ShredderCheckbox::new(&mut snap_masks.midpoint, "Midpoint")
                                    .box_size(16.0)
                                    .show(ui);
                                ui.end_row();
                                ShredderCheckbox::new(&mut snap_masks.intersect, "Intersect")
                                    .box_size(16.0)
                                    .show(ui);
                                ShredderCheckbox::new(&mut snap_masks.edge, "Edge")
                                    .box_size(16.0)
                                    .show(ui);
                                ui.end_row();
                                ShredderCheckbox::new(&mut snap_masks.surface, "Surface")
                                    .box_size(16.0)
                                    .show(ui);
                                ShredderCheckbox::new(&mut snap_masks.grid, "Grid")
                                    .box_size(16.0)
                                    .show(ui);
                                ui.end_row();
                                ShredderCheckbox::new(&mut snap_masks.axes, "Axes")
                                    .box_size(16.0)
                                    .show(ui);
                                ShredderCheckbox::new(&mut snap_masks.mesh_vertex, "Mesh Vertex")
                                    .box_size(16.0)
                                    .show(ui);
                                ui.end_row();
                            });
                    }
                }
                SketchPanelTab::Geometry => {
                    let open_pts = sk.data.open_point_indices();
                    let top_seg_count = sk.data.segments.len();
                    let item_count = sk.data.splits.len()
                        + sk.data.blends.len()
                        + top_seg_count
                        + open_pts.len();
                    let total_pts = sk.data.points.len();
                    let can_group = !sk.selected_points.is_empty();

                    ui.horizontal(|ui| {
                        ui.set_width(content_w);
                        ui.label(
                            egui::RichText::new("SKETCH ITEMS")
                                .font(text_font(11.0))
                                .strong()
                                .color(pal.text_muted),
                        );
                        ShredderBadge::new(&format!("{item_count}"))
                            .accent(ShredderAccent::Blue)
                            .show(ui);
                        ui.label(
                            egui::RichText::new(format!("{total_pts} pts"))
                                .font(text_font(10.0))
                                .color(pal.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if can_group
                                && ShredderPillButton::new("Group (J)")
                                    .accent(ShredderAccent::Blue)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                            {
                                match sk.group_selection() {
                                    Ok(msg) => toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        toast_msg = Some((err.to_owned(), ShredderAccent::Blue))
                                    }
                                }
                            }
                        });
                    });

                    let list_avail_h = (body_rect.height() * 0.42).clamp(124.0, 290.0);
                    Frame::NONE
                        .fill(pal.card_bottom)
                        .corner_radius(CornerRadius::from(14.0))
                        .inner_margin(Margin::same(8))
                        .stroke(Stroke::NONE)
                        .show(ui, |ui| {
                            let box_w = (content_w - 16.0).max(110.0);
                            ui.set_min_size(vec2(box_w, (list_avail_h - 16.0).max(70.0)));
                            ui.set_max_size(vec2(box_w, (list_avail_h - 16.0).max(70.0)));

                            egui::ScrollArea::vertical()
                                .id_salt("sketch_items_tree_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let inner_w = ui.available_width().max(100.0);
                                    ui.set_min_width(inner_w);
                                    ui.spacing_mut().item_spacing.y = 4.0;

                                    if item_count == 0 {
                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "Use Draw to click & place points in 3D",
                                            )
                                            .font(text_font(11.0))
                                            .color(pal.text_muted),
                                        );
                                    } else {
                                        render_sketch_items_tree(ui, inner_w, sk, &mut toast_msg);
                                    }
                                });
                        });

                    shredder_divider(ui);
                    render_contextual_bottom_strip(
                        ui,
                        content_w,
                        sk,
                        &mut toast_msg,
                        &mut blend_req,
                    );
                    shredder_divider(ui);
                    if render_collapsible_section_toggle(
                        ui,
                        "sketch_offset_mirror_section",
                        "OFFSET & MIRROR",
                        None,
                        false,
                    ) {
                        render_sketch_offset_and_mirror_strip(
                            ui,
                            content_w,
                            sk,
                            scene_planes,
                            &mut toast_msg,
                            &mut queued_actions,
                        );
                    }
                }
                SketchPanelTab::Constraints => {
                    render_sketch_constraints_section(
                        ui,
                        content_w,
                        body_rect.height(),
                        sk,
                        &mut toast_msg,
                    );
                }
            }
        },
    );

    tool.snap_masks = snap_masks;
    tool.pending_cad_actions.extend(queued_actions);
    if align_plane_req.is_some() {
        tool.pending_align_to_plane = align_plane_req;
    }
    if restore_3d_cam_req {
        tool.pending_restore_3d_camera = true;
    }
    if blend_req {
        tool.pending_blend_requested = true;
    }
    if let Some((msg, acc)) = toast_msg {
        tool.push_toast(msg, acc);
    }
    if collapsed {
        tool.collapse_panel_requested = true;
    }
    if confirmed {
        tool.confirm_sketch_requested = true;
    } else if cancelled {
        tool.cancel_sketch_requested = true;
    }
}

fn render_sketch_constraints_section(
    ui: &mut egui::Ui,
    content_w: f32,
    body_h: f32,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    if sk.solver_diagnostics.point_status.len() != sk.data.points.len()
        || (sk.data.constraints.is_empty() && !sk.solver_diagnostics.conflicting_constraint_ids.is_empty())
    {
        sk.refresh_solver_diagnostics();
    }
    let c_count = sk.data.constraints.len();
    let anchors = sk.effective_ruler_anchors();
    let edge_targets = sk.effective_selected_edge_targets();
    let straight_pairs = sk.selected_straight_anchor_pairs();
    let in_plane = sk.data.support.frame().is_some();
    let view_wp = sk.active_workplane;

    // --- LIVE FREECAD SOLVER DOF STATUS BANNER ---
    {
        let diag = &sk.solver_diagnostics;
        let (dot_col, status_txt, badge_acc) = match diag.state {
            SketchSolverState::FullyConstrained => (
                Color32::from_rgb(34, 197, 94),
                if sk.data.points.is_empty() {
                    "Empty Sketch · 0 DOF".to_owned()
                } else {
                    "Fully Constrained · 0 DOF".to_owned()
                },
                ShredderAccent::Green,
            ),
            SketchSolverState::UnderConstrained => (
                Color32::from_rgb(96, 165, 250),
                format!("Under-constrained · {} DOF", diag.dof),
                ShredderAccent::Blue,
            ),
            SketchSolverState::OverConstrained => (
                Color32::from_rgb(245, 158, 11),
                format!("Over-constrained · {} redundant", diag.redundant_constraint_ids.len()),
                ShredderAccent::Blue,
            ),
            SketchSolverState::Conflicting => (
                Color32::from_rgb(239, 68, 68),
                format!("Conflicting ({})", diag.conflicting_constraint_ids.len()),
                ShredderAccent::Red,
            ),
        };
        let conflict_ids = diag.conflicting_constraint_ids.clone();
        Frame::NONE
            .fill(pal.card_bottom.gamma_multiply(0.96))
            .corner_radius(CornerRadius::from(10.0))
            .inner_margin(Margin::symmetric(8, 5))
            .stroke(Stroke::new(1.0, dot_col.gamma_multiply(0.55)))
            .show(ui, |ui| {
                ui.set_width((content_w - 16.0).max(100.0));
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, dot_col);
                    ui.label(
                        egui::RichText::new(status_txt)
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_primary),
                    );
                    if !conflict_ids.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ShredderPillButton::new("Select")
                                .accent(badge_acc)
                                .height(20.0)
                                .show(ui)
                                .on_hover_text("Select conflicting constraint(s) to inspect or delete")
                                .clicked()
                                && let Some(&first_id) = conflict_ids.first()
                            {
                                sk.select_constraint(first_id);
                                sk.selected_constraint_ids = conflict_ids.clone();
                            }
                        });
                    }
                });
            });
    }

    // --- CONTEXT-AWARE FREECAD GEOMETRIC CONSTRAINT BAR ---
    Frame::NONE
        .fill(pal.card_bottom.gamma_multiply(0.95))
        .corner_radius(CornerRadius::from(12.0))
        .inner_margin(Margin::same(7))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let bar_w = (content_w - 14.0).max(100.0);
            ui.set_min_width(bar_w);
            ui.set_max_width(bar_w);
            ui.spacing_mut().item_spacing.y = 5.0;

            let n_anchors = anchors.len();
            let n_edges = edge_targets.len();
            let n_straight = straight_pairs.len();
            let has_pt = anchors.iter().any(|a| a.point_idx().is_some())
                || !sk.selected_points.is_empty();

            let n_ref_lines = sk.selected_reference_line_targets().len();
            let q_coinc = n_anchors >= 2 || (has_pt && n_edges >= 1) || n_edges >= 2;
            let q_edge_fix = has_pt && n_edges >= 1;
            let q_hv = n_anchors >= 2 || n_straight >= 1;
            let q_parallel = n_straight >= 2
                || n_anchors == 4
                || (n_ref_lines >= 1 && (n_straight >= 1 || n_anchors == 2));
            let q_perp = sk.can_apply_perpendicular_from_selection();
            let q_tangent = n_edges >= 2;
            let q_symm = sk.can_apply_symmetry_from_selection();
            let q_equal = n_straight >= 2
                || edge_targets
                    .iter()
                    .filter(|t| matches!(t, EdgeFixTarget::CurveSegment(_)))
                    .count()
                    >= 1;
            let q_dist = n_anchors == 2 || n_straight == 1;
            let q_ang = n_anchors == 3 || n_anchors == 4 || n_straight >= 2;

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(if in_plane {
                        "GEOMETRIC (LOCAL DATUM)"
                    } else {
                        "GEOMETRIC (3D)"
                    })
                    .font(text_font(10.0))
                    .strong()
                    .color(pal.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let sel_summary = match (n_anchors, n_edges) {
                        (0, 0) => "None".to_owned(),
                        (p, 0) => format!("{p} pt"),
                        (0, e) => format!("{e} edge"),
                        (p, e) => format!("{p} pt + {e} edge"),
                    };
                    ui.label(
                        egui::RichText::new(sel_summary)
                            .font(text_font(10.0))
                            .color(pal.accent_primary),
                    );
                });
            });

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                let run_btn = |ui: &mut egui::Ui,
                               lbl: &str,
                               tip: &str,
                               ready: bool,
                               acc: ShredderAccent|
                 -> bool {
                    ShredderPillButton::new(lbl)
                        .accent(if ready { acc } else { ShredderAccent::Blue })
                        .selected(ready)
                        .height(23.0)
                        .show(ui)
                        .on_hover_text(tip)
                        .clicked()
                };

                if run_btn(
                    ui,
                    "⊙ Coinc (C)",
                    "Coincident (C / M) · 2+ points, point + edge (Edge Fix), or 2 edges (live intersection)",
                    q_coinc,
                    ShredderAccent::Green,
                ) {
                    match sk.apply_coincident_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "EF Edge Fix (O)",
                    "Bilateral Edge Fix (O) · Point slides along 1+ edges/curves/axes; off-axis drag moves the host edge",
                    q_edge_fix,
                    ShredderAccent::Green,
                ) {
                    match sk.apply_edge_fix_from_selection(None) {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "H Horiz",
                    if in_plane {
                        "Local Datum Horizontal (H) · Align 2 points or straight edge(s) along local U axis"
                    } else {
                        "Horizontal (H) · Align 2 points or straight edge(s) along active plane U axis"
                    },
                    q_hv,
                    ShredderAccent::Red,
                ) {
                    match sk.apply_horizontal_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "V Vert",
                    if in_plane {
                        "Local Datum Vertical (V) · Align 2 points or straight edge(s) along local V axis"
                    } else {
                        "Vertical (V) · Align 2 points or straight edge(s) along active plane V axis"
                    },
                    q_hv,
                    ShredderAccent::Green,
                ) {
                    match sk.apply_vertical_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "// Parallel (P)",
                    "Parallel (P) · Select 2+ straight edges or 4 points",
                    q_parallel,
                    ShredderAccent::Blue,
                ) {
                    match sk.apply_parallel_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "⊥ Perp (N)",
                    "Perpendicular 90° (N) · Select 2 straight edges or 3-4 points",
                    q_perp,
                    ShredderAccent::Blue,
                ) {
                    match sk.apply_perpendicular_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "T Tangent (T)",
                    "Tangent (T) · Shift-select 2 curves/edges (e.g. Line + Circle/Ellipse/Arc)",
                    q_tangent,
                    ShredderAccent::Green,
                ) {
                    match sk.apply_tangent_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    ">< Symm (S)",
                    "Symmetry / Midpoint (S) · 3 points (A, B, Mid), 2 points + line/axis, or 1 edge + 1 point",
                    q_symm,
                    ShredderAccent::Blue,
                ) {
                    match sk.apply_symmetry_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "= Equal (E)",
                    "Equal (E) · 2+ straight edges (equal length), 2+ circles/arcs (equal radius), or 1 ellipse (make circle)",
                    q_equal,
                    ShredderAccent::Blue,
                ) {
                    match sk.apply_equal_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "Fix (L)",
                    "Lock vertex position (L)",
                    has_pt,
                    ShredderAccent::Red,
                ) {
                    match sk.create_fixed_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "Dis (D)",
                    "Direct Euclidean Distance (D) · 2 points/origins or 1 straight edge",
                    q_dist,
                    ShredderAccent::Green,
                ) {
                    match sk.create_distance_from_selection(DistanceAxisFilter::Direct) {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
                if run_btn(
                    ui,
                    "∠ Ang (A)",
                    "Local Angle (A) · 3 corner points, 4 points, or 2 straight edges",
                    q_ang,
                    ShredderAccent::Green,
                ) {
                    match sk.create_angle_from_selection() {
                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                    }
                }
            });

            // Quick Axis & Gridline Edge Fix strip whenever 1+ vertex is selected
            if has_pt {
                let first_pt = anchors
                    .iter()
                    .find_map(|a| a.point_idx())
                    .or_else(|| sk.selected_points.first().copied());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
                    ui.label(
                        egui::RichText::new("Fix to Axis/Grid:")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                    let live_step = sk.last_grid_step.max(1e-3);
                    if in_plane {
                        for (lbl, target, acc) in [
                            ("Local U", EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::X), ShredderAccent::Red),
                            ("Local V", EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::Y), ShredderAccent::Green),
                        ] {
                            if ShredderPillButton::new(lbl)
                                .accent(acc)
                                .height(20.0)
                                .show(ui)
                                .on_hover_text("Edge-Fix selected point(s) onto this Local Datum Axis")
                                .clicked()
                            {
                                match sk.apply_edge_fix_from_selection(Some(target)) {
                                    Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                    Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                                }
                            }
                        }
                        if sk.plane_grid_visible
                            && let Some(pi) = first_pt
                        {
                            for (lbl, ax_ref) in [
                                ("Grid U", ConstraintAxisRef::X),
                                ("Grid V", ConstraintAxisRef::Y),
                            ] {
                                if ShredderPillButton::new(lbl)
                                    .accent(ShredderAccent::Blue)
                                    .height(20.0)
                                    .show(ui)
                                    .on_hover_text("Edge-Fix selected point(s) onto nearest visible Local Datum Gridline")
                                    .clicked()
                                    && let Some(gt) =
                                        sk.nearest_gridline_edge_fix_target(pi, ax_ref, live_step)
                                {
                                    match sk.apply_edge_fix_from_selection(Some(gt)) {
                                        Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                        Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                                    }
                                }
                            }
                        }
                    }
                    for (lbl, target, acc) in [
                        ("World X", EdgeFixTarget::GlobalAxis(ConstraintAxisRef::X), ShredderAccent::Red),
                        ("World Y", EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Y), ShredderAccent::Green),
                        ("World Z", EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Z), ShredderAccent::Blue),
                    ] {
                        if ShredderPillButton::new(lbl)
                            .accent(acc)
                            .height(20.0)
                            .show(ui)
                            .on_hover_text("Edge-Fix selected point(s) onto this Global Axis")
                            .clicked()
                        {
                            match sk.apply_edge_fix_from_selection(Some(target)) {
                                Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                            }
                        }
                    }
                    if !in_plane
                        && let Some(pi) = first_pt
                    {
                        for (lbl, slide_ax) in [
                            ("Grid X", ConstraintAxisRef::X),
                            ("Grid Y", ConstraintAxisRef::Y),
                            ("Grid Z", ConstraintAxisRef::Z),
                        ] {
                            if ShredderPillButton::new(lbl)
                                .accent(ShredderAccent::Blue)
                                .height(20.0)
                                .show(ui)
                                .on_hover_text("Edge-Fix selected point(s) onto nearest Global Gridline")
                                .clicked()
                                && let Some(gt) =
                                    sk.nearest_gridline_edge_fix_target(pi, slide_ax, live_step)
                            {
                                match sk.apply_edge_fix_from_selection(Some(gt)) {
                                    Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                    Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                                }
                            }
                        }
                    }
                    if ShredderPillButton::new(if in_plane { "Origin (0,0)" } else { "World Origin" })
                        .accent(ShredderAccent::Blue)
                        .height(20.0)
                        .show(ui)
                        .on_hover_text("Coincident selected point(s) to Origin")
                        .clicked()
                    {
                        let orig = if in_plane {
                            ConstraintAnchor::PlaneOrigin
                        } else {
                            ConstraintAnchor::WorldOrigin
                        };
                        let mut made = 0usize;
                        for pi in sk.selected_points.clone() {
                            if sk
                                .data
                                .get_or_create_coincident_constraint(ConstraintAnchor::Point(pi), orig)
                                .is_some_and(|(_, c)| c)
                            {
                                made += 1;
                            }
                        }
                        sk.data.solve_constraints(&[]);
                        sk.refresh_solver_diagnostics();
                        *toast_msg = Some((
                            if made > 0 {
                                format!("Coincident to Origin ({made})")
                            } else {
                                "Already coincident to Origin".to_owned()
                            },
                            ShredderAccent::Green,
                        ));
                    }
                });
            }
        });

    ui.horizontal(|ui| {
        ui.set_width(content_w);
        ui.label(
            egui::RichText::new("CONSTRAINTS")
                .font(text_font(11.0))
                .strong()
                .color(pal.text_muted),
        );
        ShredderBadge::new(&format!("{c_count}"))
            .accent(ShredderAccent::Blue)
            .show(ui);
        if !in_plane {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ShredderPillButton::new("All")
                    .accent(ShredderAccent::Blue)
                    .selected(sk.show_all_workplane_constraints)
                    .height(22.0)
                    .show(ui)
                    .on_hover_text("Show constraints from hidden orthogonal depth axes too")
                    .clicked()
                {
                    sk.show_all_workplane_constraints = !sk.show_all_workplane_constraints;
                }
            });
        }
    });
    if !in_plane {
        ui.horizontal(|ui| {
            ui.set_width(content_w);
            ui.label(
                egui::RichText::new("View Plane")
                    .font(text_font(10.5))
                    .color(pal.text_muted),
            );
            let wp_badge = view_wp.short_label();
            let wp_acc = match view_wp {
                WorkplaneKind::YZ => ShredderAccent::Red,
                WorkplaneKind::XZ => ShredderAccent::Green,
                WorkplaneKind::XY | WorkplaneKind::Free3D => ShredderAccent::Blue,
            };
            ShredderBadge::new(wp_badge)
                .accent(wp_acc)
                .show(ui);
        });
    }

    let list_avail_h = (body_h * 0.24).clamp(78.0, 165.0);
    let mut clicked_cn: Option<u64> = None;
    let mut delete_cn: Option<u64> = None;
    let cn_snap = sk.data.constraints.clone();
    let cn_order: Vec<u64> = cn_snap.iter().map(|c| c.id).collect();
    let conflicting_ids_snap = sk.solver_diagnostics.conflicting_constraint_ids.clone();
    let mod_shift = ui.input(|i| i.modifiers.shift);
    let mod_ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);

    Frame::NONE
        .fill(pal.card_bottom)
        .corner_radius(CornerRadius::from(14.0))
        .inner_margin(Margin::same(8))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let box_w = (content_w - 16.0).max(110.0);
            ui.set_min_size(vec2(box_w, (list_avail_h - 16.0).max(56.0)));
            ui.set_max_size(vec2(box_w, (list_avail_h - 16.0).max(56.0)));

            egui::ScrollArea::vertical()
                .id_salt("sketch_constraints_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let inner_w = ui.available_width().max(100.0);
                    ui.set_min_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if cn_snap.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Select points or edges & use the FreeCAD bar above (C, O, H, V, P, N, T, S, E, D, A)",
                            )
                            .font(text_font(10.5))
                            .color(pal.text_muted),
                        );
                    } else {
                        for (idx, cn) in cn_snap.iter().enumerate() {
                            let is_sel = sk.selected_constraint_id == Some(cn.id)
                                || sk.selected_constraint_ids.contains(&cn.id);
                            let is_conflict = conflicting_ids_snap.contains(&cn.id);
                            let vis_in_view = sk.show_all_workplane_constraints
                                || cn.is_visible_in_workplane(view_wp, in_plane);
                            let wp_tag = cn.effective_workplane(&sk.data.support).short_label();
                            let ref_tag = if cn.is_reference { " · R" } else { "" };
                            let hid_tag = if !vis_in_view { " (hid)" } else { "" };
                            let conf_tag = if is_conflict { " ⚠" } else { "" };
                            let a_lbl = cn.pt_a.short_label();
                            let b_lbl = cn.pt_b.short_label();
                            let (row_icon, title) = match cn.kind {
                                SketchConstraintKind::Distance => {
                                    let ax_tag = if cn.direct {
                                        "Dis"
                                    } else if cn.enable_x && !cn.enable_y && !cn.enable_z {
                                        if in_plane { "dU" } else { "dX" }
                                    } else if cn.enable_y && !cn.enable_x && !cn.enable_z {
                                        if in_plane { "dV" } else { "dY" }
                                    } else if cn.enable_z && !cn.enable_x && !cn.enable_y {
                                        "dZ"
                                    } else {
                                        "XYZ"
                                    };
                                    (
                                        icons::RULER,
                                        format!(
                                            "#{} [{wp_tag}] {ax_tag} {a_lbl}-{b_lbl}{ref_tag}{hid_tag}{conf_tag}",
                                            idx + 1
                                        ),
                                    )
                                }
                                SketchConstraintKind::Angle => {
                                    let c_lbl = cn
                                        .pt_c
                                        .unwrap_or(ConstraintAnchor::Point(0))
                                        .short_label();
                                    let desc = if let Some(pd) = cn.pt_d {
                                        format!(
                                            "#{} [{wp_tag}] Ang {a_lbl}-{b_lbl} / {c_lbl}-{}",
                                            idx + 1,
                                            pd.short_label()
                                        )
                                    } else {
                                        format!("#{} [{wp_tag}] Ang {a_lbl}-{b_lbl}-{c_lbl}", idx + 1)
                                    };
                                    (icons::RULER, format!("{desc}{ref_tag}{hid_tag}{conf_tag}"))
                                }
                                SketchConstraintKind::Fixed => (
                                    icons::LOCK,
                                    format!("#{} Fix {a_lbl}{ref_tag}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::Coincident => (
                                    icons::LINK,
                                    format!("#{} ⊙ Coinc {a_lbl} = {b_lbl}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::PointOnObject => {
                                    let t_lbl = cn
                                        .edge_target
                                        .map(|t| sk.data.edge_fix_target_label(t))
                                        .unwrap_or_else(|| "Edge".to_owned());
                                    (
                                        icons::LINE_SEGMENTS,
                                        format!("#{} EF {a_lbl} on {t_lbl}{conf_tag}", idx + 1),
                                    )
                                }
                                SketchConstraintKind::Horizontal => (
                                    icons::RULER,
                                    format!("#{} H Horiz {a_lbl}-{b_lbl}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::Vertical => (
                                    icons::RULER,
                                    format!("#{} V Vert {a_lbl}-{b_lbl}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::Parallel => (
                                    icons::EQUALS,
                                    format!("#{} // Parallel {a_lbl}-{b_lbl}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::Perpendicular => (
                                    icons::FRAME_CORNERS,
                                    format!("#{} ⊥ Perp {a_lbl}-{b_lbl}{conf_tag}", idx + 1),
                                ),
                                SketchConstraintKind::Tangent => {
                                    let la = cn
                                        .edge_target
                                        .map(|t| sk.data.edge_fix_target_label(t))
                                        .unwrap_or_else(|| "A".to_owned());
                                    let lb = cn
                                        .edge_target_b
                                        .map(|t| sk.data.edge_fix_target_label(t))
                                        .unwrap_or_else(|| "B".to_owned());
                                    (
                                        icons::CIRCLE_DASHED,
                                        format!("#{} T Tangent {la} / {lb}{conf_tag}", idx + 1),
                                    )
                                }
                                SketchConstraintKind::Symmetry => {
                                    let mid_lbl = if let Some(pc) = cn.pt_c {
                                        pc.short_label()
                                    } else if let Some(t) = cn.edge_target {
                                        sk.data.edge_fix_target_label(t)
                                    } else {
                                        "Axis".to_owned()
                                    };
                                    (
                                        icons::SWAP,
                                        format!("#{} >< Symm {a_lbl}|{b_lbl} @ {mid_lbl}{conf_tag}", idx + 1),
                                    )
                                }
                                SketchConstraintKind::Equal => {
                                    let desc = if let (Some(ta), Some(tb)) =
                                        (cn.edge_target, cn.edge_target_b)
                                    {
                                        format!(
                                            "{} = {}",
                                            sk.data.edge_fix_target_label(ta),
                                            sk.data.edge_fix_target_label(tb)
                                        )
                                    } else {
                                        format!("{a_lbl}-{b_lbl}")
                                    };
                                    (
                                        icons::EQUALS,
                                        format!("#{} = Equal {desc}{conf_tag}", idx + 1),
                                    )
                                }
                            };
                            let (_exp, row_resp, rm_clicked, _) = paint_group_header_row(
                                ui,
                                inner_w,
                                ("cn_row", cn.id),
                                false,
                                row_icon,
                                &title,
                                false,
                                is_sel,
                                true,
                            );
                            if rm_clicked {
                                delete_cn = Some(cn.id);
                            } else if row_resp.clicked() {
                                clicked_cn = Some(cn.id);
                            }
                        }
                    }
                });
        });

    if let Some(cid) = delete_cn {
        for cn in &mut sk.data.constraints {
            for ch in [
                ConstraintChannel::Direct,
                ConstraintChannel::X,
                ConstraintChannel::Y,
                ConstraintChannel::Z,
                ConstraintChannel::Angle,
            ] {
                if cn.ref_for_channel(ch).is_some_and(|r| r.source_id == cid) {
                    cn.set_ref_for_channel(ch, None);
                }
            }
        }
        sk.data.constraints.retain(|c| c.id != cid);
        sk.selected_constraint_ids.retain(|&id| id != cid);
        if sk.selected_constraint_id == Some(cid) {
            if let Some(&next_id) = sk.selected_constraint_ids.last() {
                let ids = sk.selected_constraint_ids.clone();
                sk.select_constraint(next_id);
                sk.selected_constraint_ids = ids;
            } else {
                sk.clear_selection();
            }
        }
        sk.refresh_solver_diagnostics();
        *toast_msg = Some(("Constraint removed".to_owned(), ShredderAccent::Blue));
    } else if let Some(cid) = clicked_cn {
        if let Some((dst_id, dst_ch)) = sk.picking_constraint_driver {
            match sk.data.link_constraint_channel(dst_id, dst_ch, cid) {
                Ok(src_ch) => {
                    sk.data.sync_pinned_points(Vec3::Z);
                    sk.refresh_solver_diagnostics();
                    sk.picking_constraint_driver = None;
                    sk.select_constraint(dst_id);
                    *toast_msg = Some((
                        format!(
                            "Linked {} to constraint ({})",
                            dst_ch.short_label(),
                            src_ch.short_label()
                        ),
                        ShredderAccent::Green,
                    ));
                }
                Err(err) => {
                    sk.picking_constraint_driver = None;
                    *toast_msg = Some((err.to_owned(), ShredderAccent::Blue));
                }
            }
        } else {
            sk.select_constraint_in_list(&cn_order, cid, mod_shift, mod_ctrl);
        }
    }

    shredder_divider(ui);

    // --- CONSTRAINT SETTINGS ---
    Frame::NONE
        .fill(pal.card_bottom.gamma_multiply(0.95))
        .corner_radius(CornerRadius::from(12.0))
        .inner_margin(Margin::same(8))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let inner_w = (content_w - 16.0).max(100.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.y = 6.0;

            let can_create_in_view = sk.can_create_constraints_in_view();
            let avail_axes = sk.available_distance_axes();
            let sel_axis = if avail_axes.contains(&sk.pending_distance_axis) {
                sk.pending_distance_axis
            } else {
                avail_axes[0]
            };
            let sel_filter = if sk.pending_distance_direct {
                DistanceAxisFilter::Direct
            } else {
                SketchDraftSession::axis_to_distance_filter(sel_axis)
            };
            let eff_wp = sk.effective_constraint_workplane();
            let can_create_dim = can_create_in_view
                && anchors.len() == 2
                && sk
                    .data
                    .find_existing_distance_constraint_on_axis(anchors[0], anchors[1], sel_filter)
                    .is_none();
            let can_create_ang = can_create_in_view
                && ((anchors.len() == 3
                    && sk
                        .data
                        .find_existing_angle_constraint_on(anchors[0], anchors[1], anchors[2], eff_wp)
                        .is_none())
                    || (anchors.len() == 4
                        && anchors[0] != anchors[1]
                        && anchors[2] != anchors[3]
                        && sk
                            .data
                            .find_existing_angle4_constraint(
                                anchors[0],
                                anchors[1],
                                anchors[2],
                                anchors[3],
                                eff_wp,
                            )
                            .is_none()));
            let add_btn_lbl = if can_create_dim {
                Some(if sk.pending_distance_direct {
                    "+ Direct Dis (Enter)".to_owned()
                } else if in_plane {
                    format!(
                        "+ Local {} (Enter)",
                        if sel_axis == AxisDir::X { "X/U" } else { "Y/V" }
                    )
                } else {
                    format!("+ Δ{} (Enter)", sel_axis.label())
                })
            } else if can_create_ang {
                Some(if anchors.len() == 4 {
                    "+ Angle 4pt (Enter)".to_owned()
                } else {
                    "+ Local Angle (Enter)".to_owned()
                })
            } else {
                None
            };
            let has_selected_vertex = anchors.iter().any(|a| a.point_idx().is_some())
                || !sk.selected_points.is_empty();

            let Some(sel_cid) = sk.selected_constraint_id else {
                ui.label(
                    egui::RichText::new("CONSTRAINT SETTINGS")
                        .font(text_font(10.5))
                        .strong()
                        .color(pal.text_muted),
                );
                // 1-Click Radius constraints (R1, R2) for selected 3-point Circle / Ellipse
                if let Some(conic_id) = selected_conic_seg_id(sk) {
                    let pairs = sk.data.conic_diameter_radius_pairs(conic_id);
                    if !pairs.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                            for (lbl, is_dia, pa, pb) in pairs {
                                let existing = sk.data.find_existing_distance_constraint_on_axis(
                                    ConstraintAnchor::Point(pa),
                                    ConstraintAnchor::Point(pb),
                                    DistanceAxisFilter::Direct,
                                );
                                let btn_lbl = if existing.is_some() {
                                    format!("Focus {lbl}")
                                } else {
                                    format!("+ {lbl}")
                                };
                                if ShredderPillButton::new(&btn_lbl)
                                    .accent(if is_dia { ShredderAccent::Blue } else { ShredderAccent::Green })
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    if let Some(eid) = existing {
                                        sk.select_constraint(eid);
                                    } else if let Some((cid, _)) = sk
                                        .data
                                        .get_or_create_axis_distance_constraint(
                                            pa,
                                            pb,
                                            DistanceAxisFilter::Direct,
                                            eff_wp,
                                        )
                                    {
                                        sk.data.solve_constraints(&[]);
                                        sk.refresh_solver_diagnostics();
                                        sk.select_constraint(cid);
                                        *toast_msg = Some((
                                            format!("Created {lbl} dimension"),
                                            ShredderAccent::Green,
                                        ));
                                    }
                                }
                            }
                        });
                    }
                }
                if anchors.len() == 2 && (can_create_in_view || in_plane) {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        ui.label(
                            egui::RichText::new(if in_plane { "Local Dim:" } else { "Axis:" })
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                        );
                        let direct_taken = sk
                            .data
                            .find_existing_distance_constraint_on_axis(
                                anchors[0],
                                anchors[1],
                                DistanceAxisFilter::Direct,
                            )
                            .is_some();
                        let dir_lbl = if direct_taken { "Direct✓" } else { "Direct" };
                        if ShredderPillButton::new(dir_lbl)
                            .accent(ShredderAccent::Blue)
                            .selected(sk.pending_distance_direct)
                            .height(23.0)
                            .show(ui)
                            .on_hover_text("Direct Euclidean distance between the 2 anchors")
                            .clicked()
                        {
                            sk.pending_distance_direct = true;
                        }
                        for &ax in avail_axes {
                            let taken = sk
                                .data
                                .find_existing_distance_constraint_on_axis(
                                    anchors[0],
                                    anchors[1],
                                    SketchDraftSession::axis_to_distance_filter(ax),
                                )
                                .is_some();
                            let lbl = if in_plane {
                                format!(
                                    "{}{}",
                                    if ax == AxisDir::X { "U (X*)" } else { "V (Y*)" },
                                    if taken { "✓" } else { "" }
                                )
                            } else {
                                format!("{}{}", ax.label(), if taken { "✓" } else { "" })
                            };
                            let ax_acc = match ax {
                                AxisDir::X => ShredderAccent::Red,
                                AxisDir::Y => ShredderAccent::Green,
                                AxisDir::Z => ShredderAccent::Blue,
                            };
                            if ShredderPillButton::new(&lbl)
                                .accent(ax_acc)
                                .selected(!sk.pending_distance_direct && sel_axis == ax)
                                .height(23.0)
                                .show(ui)
                                .on_hover_text(if taken {
                                    "Already constrained on this axis"
                                } else if in_plane {
                                    "Local Datum Plane projected distance"
                                } else {
                                    "Constrain distance strictly along this visible axis"
                                })
                                .clicked()
                            {
                                sk.pending_distance_direct = false;
                                sk.pending_distance_axis = ax;
                            }
                        }
                    });
                }
                if add_btn_lbl.is_some() || has_selected_vertex {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        if let Some(ref lbl) = add_btn_lbl
                            && ShredderPillButton::new(lbl)
                                .accent(ShredderAccent::Green)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                        {
                            match sk.create_constraint_from_selection() {
                                Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                            }
                        }
                        if has_selected_vertex
                            && ShredderPillButton::new("Fix Position")
                                .icon(icons::LOCK)
                                .accent(ShredderAccent::Blue)
                                .height(22.0)
                                .show(ui)
                                .on_hover_text("Lock selected vertex(es) at their current coordinates")
                                .clicked()
                        {
                            match sk.create_fixed_from_selection() {
                                Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                            }
                        }
                    });
                }
                let hint = if !can_create_in_view && !in_plane {
                    "3D View · Use Geometric Constraints above (C, O, H, V, P, N, T, S, E, D, A), or snap View Cube for ortho axis dims"
                } else {
                    match anchors.len() {
                        0 => "Click or Shift-click points & edges to apply constraints (C, O, H, V, P, N, T, S, E, D, A)",
                        1 => "Shift-click an edge for Edge Fix (O), another point for H/V/Dis/Coinc, or use Fix to Axis/Grid above",
                        2 => "Click H / V / Coinc / Direct / Local U / Local V, or Shift-click an edge for Mirror Symmetry",
                        3 => "Click Local Angle (A), Perp (N), or Midpoint Symmetry (S)",
                        _ => "Click Angle 4pt (A), Parallel (P), or Perp (N)",
                    }
                };
                ui.label(
                    egui::RichText::new(hint)
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
                return;
            };

            let Some(mut cn) = sk
                .data
                .constraints
                .iter()
                .find(|c| c.id == sel_cid)
                .cloned()
            else {
                sk.selected_constraint_id = None;
                return;
            };

            let hdr = match cn.kind {
                SketchConstraintKind::Distance => {
                    let kind_tag = match sk.data.is_diameter_pair(cn.pt_a, cn.pt_b) {
                        Some(true) if cn.direct => "DIA Ø",
                        Some(false) if cn.direct => "RAD R",
                        _ => "DIS",
                    };
                    format!(
                        "{kind_tag} [{}] · {} - {}",
                        cn.effective_workplane(&sk.data.support).short_label(),
                        cn.pt_a.short_label(),
                        cn.pt_b.short_label()
                    )
                }
                SketchConstraintKind::Angle => {
                    let wp_s = cn.effective_workplane(&sk.data.support).short_label();
                    if let Some(pd) = cn.pt_d {
                        format!(
                            "ANG 4PT [{wp_s}] · {}..{} / {}..{}",
                            cn.pt_a.short_label(),
                            cn.pt_b.short_label(),
                            cn.pt_c.unwrap_or(ConstraintAnchor::Point(0)).short_label(),
                            pd.short_label()
                        )
                    } else {
                        format!(
                            "ANGLE [{wp_s}] · {} - {} - {}",
                            cn.pt_a.short_label(),
                            cn.pt_b.short_label(),
                            cn.pt_c.unwrap_or(ConstraintAnchor::Point(0)).short_label()
                        )
                    }
                }
                SketchConstraintKind::Fixed => format!("FIX POS · {}", cn.pt_a.short_label()),
                SketchConstraintKind::Coincident => format!(
                    "⊙ COINCIDENT · {} = {}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::PointOnObject => {
                    let t_lbl = cn
                        .edge_target
                        .map(|t| sk.data.edge_fix_target_label(t))
                        .unwrap_or_else(|| "Edge".to_owned());
                    format!("EF EDGE FIX · {} on {t_lbl}", cn.pt_a.short_label())
                }
                SketchConstraintKind::Horizontal => format!(
                    "H HORIZONTAL · {} - {}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::Vertical => format!(
                    "V VERTICAL · {} - {}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::Parallel => format!(
                    "// PARALLEL · {}..{}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::Perpendicular => format!(
                    "⊥ PERPENDICULAR · {}..{}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::Tangent => "T TANGENT".to_owned(),
                SketchConstraintKind::Symmetry => format!(
                    ">< SYMMETRY · {} | {}",
                    cn.pt_a.short_label(),
                    cn.pt_b.short_label()
                ),
                SketchConstraintKind::Equal => "= EQUAL".to_owned(),
            };
            ui.label(
                egui::RichText::new(hdr)
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            );
            if add_btn_lbl.is_some() || has_selected_vertex {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    if let Some(ref lbl) = add_btn_lbl
                        && ShredderPillButton::new(lbl)
                            .accent(ShredderAccent::Green)
                            .height(20.0)
                            .show(ui)
                            .clicked()
                    {
                        match sk.create_constraint_from_selection() {
                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                            Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                        }
                    }
                    if has_selected_vertex
                        && ShredderPillButton::new("Fix Position")
                            .icon(icons::LOCK)
                            .accent(ShredderAccent::Blue)
                            .height(20.0)
                            .show(ui)
                            .on_hover_text("Lock selected vertex(es) at their current coordinates")
                            .clicked()
                    {
                        match sk.create_fixed_from_selection() {
                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                            Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                        }
                    }
                });
            }

            if sk.picking_constraint_driver.is_some_and(|(id, _)| id == cn.id) {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Pick dimension in 3D or list...")
                            .font(text_font(10.5))
                            .color(pal.accent_primary),
                    );
                    if ShredderPillButton::new("Cancel")
                        .accent(ShredderAccent::Red)
                        .height(20.0)
                        .show(ui)
                        .clicked()
                    {
                        sk.picking_constraint_driver = None;
                    }
                });
            }

            let mut solve_needed = false;
            let mut changed = false;
            let mut picking_req = sk.picking_constraint_driver;

            let dropper_width = |picking: Option<(u64, ConstraintChannel)>,
                                 cn_id: u64,
                                 ch: ConstraintChannel,
                                 ref_opt: Option<crate::cad_sketch::ConstraintValueRef>|
             -> f32 {
                if picking == Some((cn_id, ch)) {
                    82.0
                } else if ref_opt.is_some() {
                    102.0
                } else {
                    58.0
                }
            };
            let render_dropper = |ui: &mut egui::Ui,
                                  ch: ConstraintChannel,
                                  ref_opt: Option<crate::cad_sketch::ConstraintValueRef>,
                                  picking: &mut Option<(u64, ConstraintChannel)>,
                                  cn_slot: &mut crate::cad_sketch::SketchConstraint,
                                  did_change: &mut bool,
                                  need_solve: &mut bool,
                                  toast: &mut Option<(String, ShredderAccent)>| {
                let is_picking = *picking == Some((cn_slot.id, ch));
                let is_linked = ref_opt.is_some();
                if let Some(mut rv) = ref_opt {
                    let sym_lbl = if rv.negated { "-d" } else { "+d" };
                    if ShredderPillButton::new(sym_lbl)
                        .accent(ShredderAccent::Blue)
                        .selected(rv.negated)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Toggle negated mirror reference (= -d) for symmetry")
                        .clicked()
                    {
                        rv.negated = !rv.negated;
                        cn_slot.set_ref_for_channel(ch, Some(rv));
                        *did_change = true;
                        *need_solve = !cn_slot.is_reference;
                        *toast = Some((
                            if rv.negated {
                                "Mirror negated (= -Ref)".to_owned()
                            } else {
                                "Positive reference (= +Ref)".to_owned()
                            },
                            ShredderAccent::Green,
                        ));
                    }
                }
                let (btn_lbl, btn_accent, tip) = if is_picking {
                    (
                        "Picking...".to_owned(),
                        ShredderAccent::Blue,
                        "Picking target dimension... (click again or Esc to cancel)".to_owned(),
                    )
                } else if let Some(rv) = ref_opt {
                    let n = cn_order
                        .iter()
                        .position(|&id| id == rv.source_id)
                        .map_or(0, |i| i + 1);
                    (
                        format!("Ref#{n}"),
                        ShredderAccent::Green,
                        format!(
                            "Linked to Constraint #{n} ({}) · Click to unlink",
                            rv.source_channel.short_label()
                        ),
                    )
                } else {
                    (
                        "Pick".to_owned(),
                        ShredderAccent::Blue,
                        "Pick another dimension arrow/pill or list item to instance".to_owned(),
                    )
                };
                let resp = ShredderPillButton::new(&btn_lbl)
                    .icon(icons::EYEDROPPER)
                    .accent(btn_accent)
                    .selected(is_picking || is_linked)
                    .height(26.0)
                    .show(ui)
                    .on_hover_text(tip);
                if resp.clicked() {
                    if is_picking {
                        *picking = None;
                    } else if is_linked {
                        cn_slot.set_ref_for_channel(ch, None);
                        *did_change = true;
                        *need_solve = !cn_slot.is_reference;
                        *toast = Some(("Unlinked dimension reference".to_owned(), ShredderAccent::Blue));
                    } else {
                        *picking = Some((cn_slot.id, ch));
                        *toast = Some((
                            "Dropper active · Click another dimension arrow, pill, or list row".to_owned(),
                            ShredderAccent::Blue,
                        ));
                    }
                }
            };

            match cn.kind {
                SketchConstraintKind::Distance => {
                    let cur_single_axis: Option<AxisDir> = if cn.direct {
                        None
                    } else {
                        match (cn.enable_x, cn.enable_y, cn.enable_z) {
                            (true, false, false) => Some(AxisDir::X),
                            (false, true, false) => Some(AxisDir::Y),
                            (false, false, true) => Some(AxisDir::Z),
                            _ => None,
                        }
                    };
                    let mut mode_buttons: Vec<Option<AxisDir>> =
                        avail_axes.iter().copied().map(Some).collect();
                    if let Some(cur_ax) = cur_single_axis
                        && !avail_axes.contains(&cur_ax)
                    {
                        mode_buttons.push(Some(cur_ax));
                    }
                    mode_buttons.push(None);

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for m_opt in mode_buttons {
                            let is_active = match m_opt {
                                None => cn.direct,
                                Some(ax) => !cn.direct && cur_single_axis == Some(ax),
                            };
                            let lbl = match m_opt {
                                None => "Direct".to_owned(),
                                Some(ax) if in_plane => format!("Δ{}*", ax.label()),
                                Some(ax) => format!("Δ{}", ax.label()),
                            };
                            let filter = match m_opt {
                                None => DistanceAxisFilter::Direct,
                                Some(ax) => SketchDraftSession::axis_to_distance_filter(ax),
                            };
                            let conflict = sk
                                .data
                                .find_existing_distance_constraint_on_axis(cn.pt_a, cn.pt_b, filter)
                                .is_some_and(|eid| eid != cn.id);
                            let mode_acc = if conflict {
                                ShredderAccent::Red
                            } else if let Some(ax) = m_opt {
                                match ax {
                                    AxisDir::X => ShredderAccent::Red,
                                    AxisDir::Y => ShredderAccent::Green,
                                    AxisDir::Z => ShredderAccent::Blue,
                                }
                            } else {
                                ShredderAccent::Blue
                            };
                            if ShredderPillButton::new(&lbl)
                                .accent(mode_acc)
                                .selected(is_active)
                                .height(24.0)
                                .show(ui)
                                .on_hover_text(if conflict {
                                    "Already constrained on this axis from another view"
                                } else if m_opt.is_none() {
                                    "3D Euclidean / Radius distance (0.00 = Coincident)"
                                } else {
                                    "Single-axis projected distance"
                                })
                                .clicked()
                            {
                                if conflict {
                                    *toast_msg = Some((
                                        "That axis is already constrained between these points".to_owned(),
                                        ShredderAccent::Red,
                                    ));
                                } else {
                                    let pts = sk.data.vec3_points();
                                    if let (Some(pa), Some(pb)) = (
                                        sk.data.resolve_anchor_pos(cn.pt_a, &pts),
                                        sk.data.resolve_anchor_pos(cn.pt_b, &pts),
                                    ) {
                                        let d = pb - pa;
                                        let (ax_x, ax_y, ax_z) = sk.data.constraint_local_axes();
                                        match m_opt {
                                            None => {
                                                cn.direct = true;
                                                cn.target_direct = d.length().max(0.0);
                                            }
                                            Some(ax) => {
                                                cn.direct = false;
                                                cn.enable_x = ax == AxisDir::X;
                                                cn.enable_y = ax == AxisDir::Y;
                                                cn.enable_z = ax == AxisDir::Z;
                                                cn.target_x = d.dot(ax_x);
                                                cn.target_y = d.dot(ax_y);
                                                cn.target_z = d.dot(ax_z);
                                            }
                                        }
                                        changed = true;
                                        solve_needed = !cn.is_reference;
                                    }
                                }
                            }
                        }
                    });

                    if cn.direct {
                        let ref_d = cn.ref_direct;
                        let drop_btn_w =
                            dropper_width(picking_req, cn.id, ConstraintChannel::Direct, ref_d);
                        let field_w = (inner_w - drop_btn_w - 6.0).max(52.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_enabled_ui(ref_d.is_none(), |ui| {
                                if ShredderNumberField::new(&mut cn.target_direct)
                                    .prefix("Dis ")
                                    .unit("mm")
                                    .range(0.0, 10000.0)
                                    .speed(0.02)
                                    .decimals(2)
                                    .width(field_w)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                {
                                    changed = true;
                                    solve_needed = !cn.is_reference;
                                }
                            });
                            render_dropper(
                                ui,
                                ConstraintChannel::Direct,
                                ref_d,
                                &mut picking_req,
                                &mut cn,
                                &mut changed,
                                &mut solve_needed,
                                toast_msg,
                            );
                        });
                        if cn.target_direct <= 1e-5 {
                            ui.label(
                                egui::RichText::new("0.00 = Coincident parametric snap")
                                    .font(text_font(10.0))
                                    .color(pal.accent_primary),
                            );
                        }
                    } else if let Some(ax) = cur_single_axis {
                        let (ch, ref_opt, mut tmp_val) = match ax {
                            AxisDir::X => (ConstraintChannel::X, cn.ref_x, cn.target_x),
                            AxisDir::Y => (ConstraintChannel::Y, cn.ref_y, cn.target_y),
                            AxisDir::Z => (ConstraintChannel::Z, cn.ref_z, cn.target_z),
                        };
                        let pfx = if in_plane {
                            format!("Δ{}* ", ax.label())
                        } else {
                            format!("Δ{} ", ax.label())
                        };
                        let dw = dropper_width(picking_req, cn.id, ch, ref_opt);
                        let nw = (inner_w - dw - 6.0).max(46.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_enabled_ui(ref_opt.is_none(), |ui| {
                                if ShredderNumberField::new(&mut tmp_val)
                                    .prefix(&pfx)
                                    .unit("mm")
                                    .speed(0.02)
                                    .decimals(2)
                                    .width(nw)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                {
                                    match ax {
                                        AxisDir::X => cn.target_x = tmp_val,
                                        AxisDir::Y => cn.target_y = tmp_val,
                                        AxisDir::Z => cn.target_z = tmp_val,
                                    }
                                    changed = true;
                                    solve_needed = !cn.is_reference;
                                }
                            });
                            render_dropper(
                                ui,
                                ch,
                                ref_opt,
                                &mut picking_req,
                                &mut cn,
                                &mut changed,
                                &mut solve_needed,
                                toast_msg,
                            );
                        });
                    } else {
                        let x_lbl = if in_plane { "X*" } else { "X" };
                        let y_lbl = if in_plane { "Y*" } else { "Y" };
                        let ref_x = cn.ref_x;
                        let ref_y = cn.ref_y;
                        let ref_z = cn.ref_z;

                        let dw_x = dropper_width(picking_req, cn.id, ConstraintChannel::X, ref_x);
                        let dw_y = dropper_width(picking_req, cn.id, ConstraintChannel::Y, ref_y);
                        let dw_z = dropper_width(picking_req, cn.id, ConstraintChannel::Z, ref_z);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let nw = (inner_w - 34.0 - dw_x - 10.0).max(46.0);
                            changed |= ShredderCheckbox::new(&mut cn.enable_x, x_lbl)
                                .box_size(16.0)
                                .show(ui)
                                .changed();
                            ui.add_enabled_ui(cn.enable_x && ref_x.is_none(), |ui| {
                                changed |= ShredderNumberField::new(&mut cn.target_x)
                                    .unit("mm")
                                    .speed(0.02)
                                    .decimals(2)
                                    .width(nw)
                                    .height(26.0)
                                    .show(ui)
                                    .changed();
                            });
                            render_dropper(
                                ui,
                                ConstraintChannel::X,
                                ref_x,
                                &mut picking_req,
                                &mut cn,
                                &mut changed,
                                &mut solve_needed,
                                toast_msg,
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let nw = (inner_w - 34.0 - dw_y - 10.0).max(46.0);
                            changed |= ShredderCheckbox::new(&mut cn.enable_y, y_lbl)
                                .box_size(16.0)
                                .show(ui)
                                .changed();
                            ui.add_enabled_ui(cn.enable_y && ref_y.is_none(), |ui| {
                                changed |= ShredderNumberField::new(&mut cn.target_y)
                                    .unit("mm")
                                    .speed(0.02)
                                    .decimals(2)
                                    .width(nw)
                                    .height(26.0)
                                    .show(ui)
                                    .changed();
                            });
                            render_dropper(
                                ui,
                                ConstraintChannel::Y,
                                ref_y,
                                &mut picking_req,
                                &mut cn,
                                &mut changed,
                                &mut solve_needed,
                                toast_msg,
                            );
                        });
                        if !in_plane {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                let nw = (inner_w - 34.0 - dw_z - 10.0).max(46.0);
                                changed |= ShredderCheckbox::new(&mut cn.enable_z, "Z")
                                    .box_size(16.0)
                                    .show(ui)
                                    .changed();
                                ui.add_enabled_ui(cn.enable_z && ref_z.is_none(), |ui| {
                                    changed |= ShredderNumberField::new(&mut cn.target_z)
                                        .unit("mm")
                                        .speed(0.02)
                                        .decimals(2)
                                        .width(nw)
                                        .height(26.0)
                                        .show(ui)
                                        .changed();
                                });
                                render_dropper(
                                    ui,
                                    ConstraintChannel::Z,
                                    ref_z,
                                    &mut picking_req,
                                    &mut cn,
                                    &mut changed,
                                    &mut solve_needed,
                                    toast_msg,
                                );
                            });
                        }
                        if changed {
                            solve_needed = !cn.is_reference;
                        }
                    }
                }
                SketchConstraintKind::Angle => {
                    let ref_a = cn.ref_angle;
                    let drop_w =
                        dropper_width(picking_req, cn.id, ConstraintChannel::Angle, ref_a);
                    let field_w = (inner_w - drop_w - 6.0).max(52.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_enabled_ui(ref_a.is_none(), |ui| {
                            if ShredderNumberField::new(&mut cn.target_angle_deg)
                                .prefix("Angle ")
                                .unit("°")
                                .range(-3600.0, 3600.0)
                                .speed(0.5)
                                .decimals(1)
                                .width(field_w)
                                .height(26.0)
                                .show(ui)
                                .changed()
                            {
                                cn.target_angle_deg = normalize_angle_360(cn.target_angle_deg);
                                changed = true;
                                solve_needed = !cn.is_reference;
                            }
                        });
                        render_dropper(
                            ui,
                            ConstraintChannel::Angle,
                            ref_a,
                            &mut picking_req,
                            &mut cn,
                            &mut changed,
                            &mut solve_needed,
                            toast_msg,
                        );
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        for (preset_deg, p_lbl) in [(0.0_f32, "0° Parallel"), (90.0, "90° Perp"), (180.0, "180°")] {
                            let active_p = (cn.target_angle_deg - preset_deg).abs() < 0.2;
                            if ShredderPillButton::new(p_lbl)
                                .accent(ShredderAccent::Blue)
                                .selected(active_p)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                            {
                                cn.target_angle_deg = preset_deg;
                                cn.ref_angle = None;
                                changed = true;
                                solve_needed = !cn.is_reference;
                            }
                        }
                        let inv_lbl = if cn.inverted {
                            "Inverted (CW)"
                        } else {
                            "Invert (Conjugate)"
                        };
                        if ShredderPillButton::new(inv_lbl)
                            .icon(icons::ARROW_COUNTER_CLOCKWISE)
                            .accent(ShredderAccent::Blue)
                            .selected(cn.inverted)
                            .height(22.0)
                            .show(ui)
                            .on_hover_text("Flip angle to conjugate (360° - θ) sweeping in the opposite direction")
                            .clicked()
                        {
                            cn.target_angle_deg = normalize_angle_360(360.0 - cn.target_angle_deg);
                            cn.inverted = !cn.inverted;
                            changed = true;
                        }
                    });
                }
                SketchConstraintKind::Fixed => {
                    ui.label(
                        egui::RichText::new("Locked Coordinates")
                            .font(text_font(10.5))
                            .color(pal.text_muted),
                    );
                    let f_w = inner_w.max(64.0);
                    for (axis_lbl, idx) in [("X ", 0usize), ("Y ", 1usize), ("Z ", 2usize)] {
                        if ShredderNumberField::new(&mut cn.fixed_pos[idx])
                            .prefix(axis_lbl)
                            .unit("mm")
                            .speed(0.02)
                            .decimals(3)
                            .width(f_w)
                            .height(24.0)
                            .show(ui)
                            .changed()
                        {
                            cn.fixed_pos = sk
                                .data
                                .support
                                .project_point(Vec3::from_array(cn.fixed_pos))
                                .to_array();
                            changed = true;
                            solve_needed = !cn.is_reference;
                        }
                    }
                }
                SketchConstraintKind::PointOnObject => {
                    let target_desc = cn
                        .edge_target
                        .map(|t| sk.data.edge_fix_target_label(t))
                        .unwrap_or_else(|| "Edge".to_owned());
                    ui.label(
                        egui::RichText::new(format!(
                            "{} slides along {} · Dragging off-axis moves the host edge. Add a 2nd Edge Fix on the same point for a live intersection.",
                            cn.pt_a.short_label(),
                            target_desc
                        ))
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                    );
                }
                SketchConstraintKind::Coincident => {
                    ui.label(
                        egui::RichText::new(format!(
                            "Bilateral Coincident: {} and {} stay locked together without destroying separate curve topology.",
                            cn.pt_a.short_label(),
                            cn.pt_b.short_label()
                        ))
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                    );
                }
                SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical => {
                    let dir_name = if cn.kind == SketchConstraintKind::Horizontal {
                        if in_plane { "Local Datum U (Horizontal)" } else { "Horizontal" }
                    } else if in_plane {
                        "Local Datum V (Vertical)"
                    } else {
                        "Vertical"
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "Keeps {} and {} aligned along {dir_name}.",
                            cn.pt_a.short_label(),
                            cn.pt_b.short_label()
                        ))
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                    );
                }
                SketchConstraintKind::Parallel
                | SketchConstraintKind::Perpendicular
                | SketchConstraintKind::Tangent
                | SketchConstraintKind::Symmetry
                | SketchConstraintKind::Equal => {
                    ui.label(
                        egui::RichText::new(format!(
                            "Active {} geometric constraint solved continuously during drags.",
                            cn.kind.short_name()
                        ))
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                    );
                }
            }

            if !cn.kind.is_geometric()
                && ShredderCheckbox::new(&mut cn.is_reference, "Reference (Arrow Only)")
                    .box_size(16.0)
                    .show(ui)
                    .changed()
            {
                changed = true;
                solve_needed = !cn.is_reference;
            }

            sk.picking_constraint_driver = picking_req;
            if changed
                && let Some(slot) = sk.data.constraints.iter_mut().find(|c| c.id == sel_cid)
            {
                *slot = cn;
                if solve_needed {
                    sk.data.solve_constraints(&[]);
                    sk.data.sync_pinned_points(Vec3::Z);
                }
                sk.refresh_solver_diagnostics();
            }
        });
}

fn render_sketch_items_tree(
    ui: &mut egui::Ui,
    width: f32,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    let drag_mem_id = Id::new("sketch_items_drag_reorder");
    let mut drag_state = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Option<ReorderDragState>>(drag_mem_id).flatten());
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let ptr_pos = ui.input(|i| i.pointer.interact_pos());
    let shift = ui.input(|i| i.modifiers.shift);
    let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);

    let split_snapshot = sk.data.splits.clone();
    let blend_snapshot = sk.data.blends.clone();
    let seg_snapshot = sk.data.segments.clone();
    let open_pts = sk.data.open_point_indices();

    let mut visible_rows: Vec<(String, TreeRowKey)> = Vec::new();
    let mut toggle_split_expand: Option<u64> = None;
    let mut toggle_blend_expand: Option<u64> = None;
    let mut toggle_seg_expand: Option<u64> = None;
    let mut clicked_row: Option<(usize, String, TreeRowKey)> = None;
    let mut ungroup_split: Option<u64> = None;
    let mut ungroup_blend: Option<u64> = None;
    let mut remove_seg: Option<u64> = None;
    let mut drop_action: Option<PointDropAction> = None;

    let open_drag_pt = match drag_state {
        Some(ReorderDragState {
            kind: ReorderKind::OpenPoint(pt_idx),
            ..
        }) => Some(pt_idx),
        _ => None,
    };

    // 1. Splits (flat top-level items with pieces & marks)
    for (si, sp) in split_snapshot.iter().enumerate() {
        let sp_ctx = format!("sp:{}", sp.id);
        let sp_row_idx = visible_rows.len();
        visible_rows.push((sp_ctx.clone(), TreeRowKey::Split(sp.id)));
        let sp_sel = sk.selection_focus == SketchSelectionFocus::Split(sp.id)
            || matches!(
                sk.selection_focus,
                SketchSelectionFocus::SplitPiece { split_id, .. } if split_id == sp.id
            );
        let piece_cnt = sk.data.split_piece_count(sp);
        let title = format!("Split #{} · {} pcs", si + 1, piece_cnt);
        let (exp_clicked, row_resp, rm_clicked, _) = paint_group_header_row(
            ui,
            width,
            ("sp_row", sp.id),
            sp.expanded,
            icons::SCISSORS,
            &title,
            false,
            sp_sel,
            false,
        );
        if exp_clicked {
            toggle_split_expand = Some(sp.id);
        } else if rm_clicked {
            ungroup_split = Some(sp.id);
        } else if row_resp.clicked() {
            clicked_row = Some((sp_row_idx, sp_ctx, TreeRowKey::Split(sp.id)));
        }

        if sp.expanded {
            for p_i in 0..piece_cnt {
                let pc_ctx = format!("spc:{}:{p_i}", sp.id);
                let pc_row_idx = visible_rows.len();
                visible_rows.push((pc_ctx.clone(), TreeRowKey::SplitPiece(sp.id, p_i)));
                let p_sel = sk.selected_split_pieces.contains(&(sp.id, p_i))
                    || sk.selection_focus
                        == SketchSelectionFocus::SplitPiece {
                            split_id: sp.id,
                            piece_idx: p_i,
                        };
                let is_dot = sp.hidden_pieces.contains(&p_i);
                let row_w = (width - 14.0).max(80.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 24.0), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let bg = if p_sel {
                        lerp_color(pal.surface_hover, pal.accent_primary, 0.28)
                    } else if resp.hovered() {
                        pal.surface_hover
                    } else {
                        pal.surface.gamma_multiply(0.36)
                    };
                    ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);
                    let lbl = if is_dot {
                        format!("Piece {} · Dotted (X)", p_i + 1)
                    } else {
                        format!("Piece {}", p_i + 1)
                    };
                    let lg = ui
                        .painter()
                        .layout_no_wrap(lbl, text_font(11.5), pal.text_primary);
                    ui.painter().galley(
                        pos2(rect.left() + 10.0, rect.center().y - lg.size().y * 0.5),
                        lg,
                        pal.text_primary,
                    );
                    if resp.clicked() {
                        clicked_row = Some((
                            pc_row_idx,
                            pc_ctx,
                            TreeRowKey::SplitPiece(sp.id, p_i),
                        ));
                    }
                });
            }
            if !sp.marks.is_empty() {
                for (mi, m) in sp.marks.iter().enumerate() {
                    let mk_ctx = format!("mk:{}:{mi}:{}", sp.id, m.point_idx);
                    let mk_row_idx = visible_rows.len();
                    visible_rows.push((mk_ctx.clone(), TreeRowKey::Point(m.point_idx)));
                    let row_w = (width - 14.0).max(80.0);
                    let pt_sel = sk.selected_points.contains(&m.point_idx)
                        && sk.selection_focus == SketchSelectionFocus::Points;
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 22.0), Sense::click());
                        let bg = if pt_sel {
                            lerp_color(pal.surface_hover, pal.accent_primary, 0.25)
                        } else if resp.hovered() {
                            pal.surface_hover
                        } else {
                            pal.surface.gamma_multiply(0.32)
                        };
                        ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);
                        let kind_tag = if m.is_perpendicular { "Perp" } else { "Pin" };
                        let lg = ui.painter().layout_no_wrap(
                            format!("Mark Pt {} ({kind_tag}) · t={:.2}", m.point_idx + 1, m.t),
                            text_font(11.0),
                            pal.text_muted,
                        );
                        ui.painter().galley(
                            pos2(rect.left() + 10.0, rect.center().y - lg.size().y * 0.5),
                            lg,
                            pal.text_muted,
                        );
                        if resp.clicked() {
                            clicked_row =
                                Some((mk_row_idx, mk_ctx, TreeRowKey::Point(m.point_idx)));
                        }
                    });
                }
            } else {
                for (mi, &pi) in sp.split_points.iter().enumerate() {
                    let mk_ctx = format!("mk:{}:{mi}:{pi}", sp.id);
                    let mk_row_idx = visible_rows.len();
                    visible_rows.push((mk_ctx.clone(), TreeRowKey::Point(pi)));
                    let t_val = sk.data.point_pins.get(&pi).map(|p| p.t).unwrap_or(0.5);
                    let row_w = (width - 14.0).max(80.0);
                    let pt_sel = sk.selected_points.contains(&pi)
                        && sk.selection_focus == SketchSelectionFocus::Points;
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 22.0), Sense::click());
                        let bg = if pt_sel {
                            lerp_color(pal.surface_hover, pal.accent_primary, 0.25)
                        } else if resp.hovered() {
                            pal.surface_hover
                        } else {
                            pal.surface.gamma_multiply(0.32)
                        };
                        ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);
                        let lg = ui.painter().layout_no_wrap(
                            format!("Mark Pt {} · t={:.2}", pi + 1, t_val),
                            text_font(11.0),
                            pal.text_muted,
                        );
                        ui.painter().galley(
                            pos2(rect.left() + 10.0, rect.center().y - lg.size().y * 0.5),
                            lg,
                            pal.text_muted,
                        );
                        if resp.clicked() {
                            clicked_row = Some((mk_row_idx, mk_ctx, TreeRowKey::Point(pi)));
                        }
                    });
                }
            }
        }
    }

    // 2. Blend Curves (with owned Endpoint 1 & Endpoint 2 vertices)
    for (bi, bl) in blend_snapshot.iter().enumerate() {
        let bl_ctx = format!("bl:{}", bl.id);
        let bl_row_idx = visible_rows.len();
        visible_rows.push((bl_ctx.clone(), TreeRowKey::Blend(bl.id)));
        let bl_sel = sk.selection_focus == SketchSelectionFocus::Blend(bl.id);
        let title = format!(
            "Blend #{} · G{}/G{} ({:.0}%->{:.0}%)",
            bi + 1,
            bl.continuity_a,
            bl.continuity_b,
            bl.t_a * 100.0,
            bl.t_b * 100.0
        );
        let (exp_clicked, row_resp, rm_clicked, _) = paint_group_header_row(
            ui,
            width,
            ("bl_row", bl.id),
            bl.expanded,
            icons::BEZIER_CURVE,
            &title,
            false,
            bl_sel,
            false,
        );
        if exp_clicked {
            toggle_blend_expand = Some(bl.id);
        } else if rm_clicked {
            ungroup_blend = Some(bl.id);
        } else if row_resp.clicked() {
            clicked_row = Some((bl_row_idx, bl_ctx, TreeRowKey::Blend(bl.id)));
        }

        if bl.expanded {
            for (side_idx, (ep_opt, t_val)) in [(bl.pt_a, bl.t_a), (bl.pt_b, bl.t_b)].into_iter().enumerate() {
                let Some(pi) = ep_opt.filter(|&i| i < sk.data.points.len()) else {
                    continue;
                };
                let ep_ctx = format!("bep:{}:{side_idx}:{pi}", bl.id);
                let ep_row_idx = visible_rows.len();
                visible_rows.push((ep_ctx.clone(), TreeRowKey::Point(pi)));
                let pt_sel = sk.selected_points.contains(&pi)
                    && sk.selection_focus == SketchSelectionFocus::Points;
                let row_w = (width - 14.0).max(80.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 22.0), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let bg = if pt_sel {
                        lerp_color(pal.surface_hover, pal.accent_primary, 0.25)
                    } else if resp.hovered() {
                        pal.surface_hover
                    } else {
                        pal.surface.gamma_multiply(0.32)
                    };
                    ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);
                    let lg = ui.painter().layout_no_wrap(
                        format!(
                            "End {} · Pt {} · {:.0}%",
                            side_idx + 1,
                            pi + 1,
                            t_val * 100.0
                        ),
                        text_font(11.0),
                        if pt_sel { pal.text_primary } else { pal.text_muted },
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 10.0, rect.center().y - lg.size().y * 0.5),
                        lg,
                        if pt_sel { pal.text_primary } else { pal.text_muted },
                    );
                    if resp.clicked() {
                        clicked_row = Some((ep_row_idx, ep_ctx, TreeRowKey::Point(pi)));
                    }
                });
            }
        }
    }

    // 3. Flat Point Groups (supports reorder, drag-into from Open or Group A -> x2, replace -> x2)
    let mut group_box_rects: Vec<Rect> = Vec::new();
    for (gi, seg) in seg_snapshot.iter().enumerate() {
        let seg_ctx = format!("gr:{}", seg.id);
        let seg_row_idx = visible_rows.len();
        visible_rows.push((seg_ctx.clone(), TreeRowKey::Group(seg.id)));
        let seg_sel = sk.selected_group_ids.contains(&seg.id)
            || sk.selection_focus == SketchSelectionFocus::Group(seg.id);
        let eff_kind = seg.effective_kind();
        let has_split = sk
            .data
            .splits
            .iter()
            .any(|s| s.host == Some(EdgeTargetRef::Segment(seg.id)));
        let split_tag = if has_split { " · Split" } else { "" };
        let title = format!(
            "Group #{} · {} ({}){}",
            gi + 1,
            eff_kind.short_label(),
            seg.point_indices.len(),
            split_tag
        );
        let (exp_clicked, row_resp, rm_clicked, header_rect) = paint_group_header_row(
            ui,
            width,
            ("seg_row", seg.id),
            seg.expanded,
            icons::LINE_SEGMENTS,
            &title,
            seg.closed,
            seg_sel,
            false,
        );
        group_box_rects.push(header_rect);
        if exp_clicked {
            toggle_seg_expand = Some(seg.id);
        } else if rm_clicked {
            remove_seg = Some(seg.id);
        } else if row_resp.clicked() {
            clicked_row = Some((seg_row_idx, seg_ctx, TreeRowKey::Group(seg.id)));
        }

        let children_rect_opt = if seg.expanded {
            render_group_points_rows(
                ui,
                width,
                seg,
                14.0,
                sk,
                &mut drag_state,
                &mut visible_rows,
                &mut clicked_row,
                &mut drop_action,
                primary_down,
                ptr_pos,
            )
        } else {
            None
        };
        if let Some(cr) = children_rect_opt {
            group_box_rects.push(cr);
        }

        // Hovering a dragged point over another group's header inserts it (linking x2 if from another group!)
        let dragged_pt_opt = drag_state.and_then(|ds| match ds.kind {
            ReorderKind::OpenPoint(pt) => Some((None, pt)),
            ReorderKind::GroupPoint { seg_id, pt_idx } if seg_id != seg.id => {
                Some((Some(seg_id), pt_idx))
            }
            _ => None,
        });
        if drop_action.is_none()
            && let Some((_, pt_idx)) = dragged_pt_opt
            && ptr_pos.is_some_and(|p| header_rect.contains(p))
        {
            ui.painter().rect_stroke(
                header_rect,
                CornerRadius::from(8.0),
                Stroke::new(1.5, pal.accent_green),
                StrokeKind::Inside,
            );
            if !primary_down {
                drop_action = Some(PointDropAction::InsertIntoGroup {
                    target_seg_id: seg.id,
                    pt_idx,
                    slot: None,
                });
                drag_state = None;
            }
        }
    }

    // Drop zone to drag a point OUT of its current group cleanly
    if let Some(ReorderDragState {
        kind: ReorderKind::GroupPoint { seg_id, .. },
        from_idx,
    }) = drag_state
    {
        let (dz_rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
        let pointer_outside_groups = ptr_pos.is_some_and(|p| {
            dz_rect.contains(p) || !group_box_rects.iter().any(|r| r.contains(p))
        });
        let stroke_col = if pointer_outside_groups {
            pal.accent_green
        } else {
            pal.text_muted.gamma_multiply(0.45)
        };
        ui.painter().rect(
            dz_rect,
            CornerRadius::from(8.0),
            if pointer_outside_groups {
                pal.accent_green.gamma_multiply(0.16)
            } else {
                pal.surface.gamma_multiply(0.35)
            },
            Stroke::new(1.25, stroke_col),
            StrokeKind::Inside,
        );
        let dz_lbl = ui.painter().layout_no_wrap(
            "Drop here to remove from group".to_owned(),
            text_font(10.5),
            if pointer_outside_groups {
                pal.accent_green
            } else {
                pal.text_muted
            },
        );
        ui.painter().galley(
            dz_rect.center() - dz_lbl.size() * 0.5,
            dz_lbl,
            if pointer_outside_groups {
                pal.accent_green
            } else {
                pal.text_muted
            },
        );
        if !primary_down && pointer_outside_groups && drop_action.is_none() {
            drop_action = Some(PointDropAction::RemoveFromGroup {
                seg_id,
                from_local: from_idx,
            });
            drag_state = None;
        }
    }

    // 4. Loose Open Points (not inside any Point Group — draggable into any Group!)
    for &pt_idx in &open_pts {
        let op_ctx = format!("op:{pt_idx}");
        let op_row_idx = visible_rows.len();
        visible_rows.push((op_ctx.clone(), TreeRowKey::Point(pt_idx)));
        let pt_sel = sk.selected_points.contains(&pt_idx)
            && sk.selection_focus == SketchSelectionFocus::Points;
        let is_dragged = open_drag_pt == Some(pt_idx);
        let row_h = 26.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click_and_drag());
        if resp.hovered() || is_dragged {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if resp.drag_started() {
            drag_state = Some(ReorderDragState {
                kind: ReorderKind::OpenPoint(pt_idx),
                from_idx: pt_idx,
            });
        }
        let bg = if is_dragged {
            lerp_color(pal.surface_hover, pal.accent_green, 0.34)
        } else if pt_sel {
            lerp_color(pal.surface_hover, pal.accent_primary, 0.25)
        } else if resp.hovered() {
            pal.surface_hover
        } else {
            pal.surface.gamma_multiply(0.5)
        };
        ui.painter().rect_filled(rect, CornerRadius::from(7.0), bg);
        let grip_g = ui.painter().layout_no_wrap(
            icons::DOTS_SIX_VERTICAL.to_owned(),
            icon_font(11.0),
            pal.text_muted,
        );
        ui.painter().galley(
            pos2(rect.left() + 6.0, rect.center().y - grip_g.size().y * 0.5),
            grip_g,
            pal.text_muted,
        );
        let left_g = ui.painter().layout_no_wrap(
            icons::CIRCLE.to_owned(),
            icon_font(7.5),
            if pt_sel { pal.accent_primary } else { pal.text_muted },
        );
        ui.painter().galley(
            pos2(rect.left() + 20.0, rect.center().y - left_g.size().y * 0.5),
            left_g,
            if pt_sel { pal.accent_primary } else { pal.text_muted },
        );
        let lbl_g = ui.painter().layout_no_wrap(
            format!("Point {}", pt_idx + 1),
            text_font(12.0),
            pal.text_primary,
        );
        ui.painter().galley(
            pos2(rect.left() + 33.0, rect.center().y - lbl_g.size().y * 0.5),
            lbl_g,
            pal.text_primary,
        );
        let open_g = ui.painter().layout_no_wrap(
            "Open · Drag".to_owned(),
            text_font(10.0),
            pal.text_muted,
        );
        ui.painter().galley(
            pos2(
                rect.right() - open_g.size().x - 8.0,
                rect.center().y - open_g.size().y * 0.5,
            ),
            open_g,
            pal.text_muted,
        );
        if resp.clicked() {
            clicked_row = Some((op_row_idx, op_ctx, TreeRowKey::Point(pt_idx)));
        }
    }

    if !primary_down {
        drag_state = None;
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(drag_mem_id, drag_state));

    if let Some(sid) = toggle_split_expand
        && let Some(sp) = sk.data.splits.iter_mut().find(|s| s.id == sid)
    {
        sp.expanded = !sp.expanded;
    }
    if let Some(bid) = toggle_blend_expand
        && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
    {
        bl.expanded = !bl.expanded;
    }
    if let Some(sid) = toggle_seg_expand
        && let Some(sg) = sk.data.segments.iter_mut().find(|s| s.id == sid)
    {
        sg.expanded = !sg.expanded;
    }
    if let Some(sid) = ungroup_split
        && sk.data.ungroup_split(sid)
    {
        sk.selected_split_pieces.retain(|&(id, _)| id != sid);
        if matches!(
            sk.selection_focus,
            SketchSelectionFocus::Split(id) | SketchSelectionFocus::SplitPiece { split_id: id, .. }
                if id == sid
        ) {
            sk.selection_focus = SketchSelectionFocus::None;
        }
        *toast_msg = Some(("Split removed (curve kept)".to_owned(), ShredderAccent::Blue));
    }
    if let Some(bid) = ungroup_blend
        && sk.data.ungroup_blend(bid)
    {
        sk.clear_selection();
        *toast_msg = Some(("Blend removed".to_owned(), ShredderAccent::Blue));
    }
    if let Some(sid) = remove_seg
        && sk.data.delete_segment(sid)
    {
        sk.selected_group_ids.retain(|&id| id != sid);
        if sk.selection_focus == SketchSelectionFocus::Group(sid) {
            sk.selection_focus = SketchSelectionFocus::None;
        }
        *toast_msg = Some(("Group removed (points kept)".to_owned(), ShredderAccent::Blue));
    }

    if let Some(op) = drop_action {
        match op {
            PointDropAction::ReorderInGroup {
                seg_id,
                from_local,
                to_local,
            } => {
                if sk.data.reorder_point_in_segment(seg_id, from_local, to_local) {
                    *toast_msg = Some(("Reordered group point".to_owned(), ShredderAccent::Blue));
                }
            }
            PointDropAction::InsertIntoGroup {
                target_seg_id,
                pt_idx,
                slot,
            } => {
                if sk
                    .data
                    .insert_open_point_into_segment(target_seg_id, pt_idx, slot)
                {
                    let refs = sk.data.point_reference_count(pt_idx);
                    sk.select_group(target_seg_id, false);
                    let msg = if refs >= 2 {
                        format!("Shared Point {} (x{refs})", pt_idx + 1)
                    } else {
                        format!("Inserted Point {} into group", pt_idx + 1)
                    };
                    *toast_msg = Some((msg, ShredderAccent::Green));
                }
            }
            PointDropAction::ReplaceInGroup {
                target_seg_id,
                target_local,
                pt_idx,
            } => {
                if sk
                    .data
                    .replace_point_in_segment(target_seg_id, target_local, pt_idx)
                {
                    let refs = sk.data.point_reference_count(pt_idx);
                    sk.select_group(target_seg_id, false);
                    let msg = if refs >= 2 {
                        format!("Replaced with shared Point {} (x{refs})", pt_idx + 1)
                    } else {
                        format!("Replaced group point with Point {}", pt_idx + 1)
                    };
                    *toast_msg = Some((msg, ShredderAccent::Green));
                }
            }
            PointDropAction::RemoveFromGroup { seg_id, from_local } => {
                if sk.data.remove_point_from_segment(seg_id, from_local) {
                    *toast_msg = Some(("Removed point from group".to_owned(), ShredderAccent::Blue));
                }
            }
        }
    } else if let Some((row_idx, ctx_id, key)) = clicked_row {
        apply_sketch_tree_click(sk, &visible_rows, row_idx, &ctx_id, key, shift, ctrl);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeRowKey {
    Split(u64),
    SplitPiece(u64, usize),
    Blend(u64),
    Group(u64),
    Point(usize),
}

pub(crate) fn apply_sketch_tree_click(
    sk: &mut SketchDraftSession,
    visible_rows: &[(String, TreeRowKey)],
    clicked_idx: usize,
    clicked_ctx: &str,
    key: TreeRowKey,
    shift: bool,
    ctrl: bool,
) {
    if shift && !visible_rows.is_empty() {
        let anchor_idx = sk
            .last_clicked_tree_item
            .as_deref()
            .and_then(|aid| visible_rows.iter().position(|(cid, _)| cid == aid))
            .unwrap_or(clicked_idx);
        let (lo, hi) = if anchor_idx <= clicked_idx {
            (anchor_idx, clicked_idx)
        } else {
            (clicked_idx, anchor_idx)
        };
        let slice = &visible_rows[lo..=hi.min(visible_rows.len().saturating_sub(1))];
        match key {
            TreeRowKey::Point(pi) => {
                if !ctrl {
                    sk.selected_points.clear();
                    sk.selected_group_ids.clear();
                    sk.selected_chain_ids.clear();
                    sk.selected_split_pieces.clear();
                    sk.selected_handle = None;
                    sk.selected_constraint_id = None;
                    sk.selected_constraint_ids.clear();
                }
                for &(_, rkey) in slice {
                    if let TreeRowKey::Point(p) = rkey
                        && p < sk.data.points.len()
                        && !sk.selected_points.contains(&p)
                    {
                        sk.selected_points.push(p);
                    }
                }
                if pi < sk.data.points.len() && !sk.selected_points.contains(&pi) {
                    sk.selected_points.push(pi);
                }
                sk.selected_anchors = sk
                    .selected_points
                    .iter()
                    .map(|&i| ConstraintAnchor::Point(i))
                    .collect();
                sk.last_active_point = Some(pi);
                sk.selection_focus = if sk.selected_points.is_empty() {
                    SketchSelectionFocus::None
                } else {
                    SketchSelectionFocus::Points
                };
            }
            TreeRowKey::Group(gid) => {
                if !ctrl {
                    sk.clear_selection();
                }
                for &(_, rkey) in slice {
                    if let TreeRowKey::Group(g) = rkey
                        && !sk.selected_group_ids.contains(&g)
                    {
                        sk.selected_group_ids.push(g);
                    }
                }
                if !sk.selected_group_ids.contains(&gid) {
                    sk.selected_group_ids.push(gid);
                }
                sk.selection_focus = SketchSelectionFocus::Group(gid);
            }
            TreeRowKey::SplitPiece(sid, p_idx) => {
                if !ctrl {
                    sk.clear_selection();
                }
                for &(_, rkey) in slice {
                    if let TreeRowKey::SplitPiece(s, p) = rkey
                        && !sk.selected_split_pieces.contains(&(s, p))
                    {
                        sk.selected_split_pieces.push((s, p));
                    }
                }
                if !sk.selected_split_pieces.contains(&(sid, p_idx)) {
                    sk.selected_split_pieces.push((sid, p_idx));
                }
                sk.selection_focus = SketchSelectionFocus::SplitPiece {
                    split_id: sid,
                    piece_idx: p_idx,
                };
            }
            TreeRowKey::Split(sid) => sk.select_split(sid),
            TreeRowKey::Blend(bid) => sk.select_blend(bid),
        }
        sk.subtool = SketchSubtool::Select;
        return;
    }

    match key {
        TreeRowKey::Split(sid) => {
            if ctrl && sk.selection_focus == SketchSelectionFocus::Split(sid) {
                sk.clear_selection();
            } else {
                sk.select_split(sid);
            }
        }
        TreeRowKey::SplitPiece(sid, p_idx) => sk.select_split_piece(sid, p_idx, ctrl),
        TreeRowKey::Blend(bid) => {
            if ctrl && sk.selection_focus == SketchSelectionFocus::Blend(bid) {
                sk.clear_selection();
            } else {
                sk.select_blend(bid);
            }
        }
        TreeRowKey::Group(sid) => sk.select_group(sid, ctrl),
        TreeRowKey::Point(pi) => sk.toggle_point_selection(pi, ctrl),
    }
    sk.last_clicked_tree_item = Some(clicked_ctx.to_owned());
    sk.subtool = SketchSubtool::Select;
}

#[allow(clippy::too_many_arguments)]
fn render_group_points_rows(
    ui: &mut egui::Ui,
    width: f32,
    seg: &CurveSegment,
    indent: f32,
    sk: &SketchDraftSession,
    drag_state: &mut Option<ReorderDragState>,
    visible_rows: &mut Vec<(String, TreeRowKey)>,
    clicked_row: &mut Option<(usize, String, TreeRowKey)>,
    drop_action: &mut Option<PointDropAction>,
    primary_down: bool,
    ptr_pos: Option<Pos2>,
) -> Option<Rect> {
    let pal = active_palette(ui.ctx());
    let is_spline = seg.effective_kind().is_spline_with_handles();
    let mut pt_row_rects: Vec<(usize, Rect)> = Vec::new();
    let row_w = (width - indent).max(80.0);

    for (local_i, &pt_idx) in seg.point_indices.iter().enumerate() {
        let gp_ctx = format!("gp:{}:{local_i}:{pt_idx}", seg.id);
        let gp_row_idx = visible_rows.len();
        visible_rows.push((gp_ctx.clone(), TreeRowKey::Point(pt_idx)));
        let pt_sel = sk.selected_points.contains(&pt_idx)
            && sk.selection_focus == SketchSelectionFocus::Points;
        let is_dragged = drag_state.is_some_and(|d| {
            matches!(d.kind, ReorderKind::GroupPoint { seg_id, .. } if seg_id == seg.id)
                && d.from_idx == local_i
        });

        ui.horizontal(|ui| {
            ui.add_space(indent);
            let (rect, resp) =
                ui.allocate_exact_size(vec2(row_w, 24.0), Sense::click_and_drag());
            pt_row_rects.push((local_i, rect));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if resp.drag_started() {
                *drag_state = Some(ReorderDragState {
                    kind: ReorderKind::GroupPoint {
                        seg_id: seg.id,
                        pt_idx,
                    },
                    from_idx: local_i,
                });
            }
            if resp.clicked() {
                *clicked_row = Some((gp_row_idx, gp_ctx, TreeRowKey::Point(pt_idx)));
            }

            let bg = if is_dragged {
                lerp_color(pal.surface_hover, pal.accent_primary, 0.38)
            } else if pt_sel {
                lerp_color(pal.surface_hover, pal.accent_primary, 0.25)
            } else if resp.hovered() {
                pal.surface_hover
            } else {
                pal.surface.gamma_multiply(0.36)
            };
            ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);

            let grip_g = ui.painter().layout_no_wrap(
                icons::DOTS_SIX_VERTICAL.to_owned(),
                icon_font(11.0),
                pal.text_muted,
            );
            ui.painter().galley(
                pos2(rect.left() + 6.0, rect.center().y - grip_g.size().y * 0.5),
                grip_g,
                pal.text_muted,
            );

            let lbl_g = ui.painter().layout_no_wrap(
                format!("Point {}", pt_idx + 1),
                text_font(11.5),
                pal.text_primary,
            );
            ui.painter().galley(
                pos2(rect.left() + 21.0, rect.center().y - lbl_g.size().y * 0.5),
                lbl_g,
                pal.text_primary,
            );

            let ref_cnt = sk.data.point_reference_count(pt_idx);
            let mut right_tag_x = rect.right() - 7.0;
            if is_spline {
                let mode = seg.handle_mode_for(pt_idx);
                if mode != BezierHandleMode::Auto {
                    let tag_g = ui.painter().layout_no_wrap(
                        mode.label().to_owned(),
                        text_font(10.0),
                        pal.text_muted,
                    );
                    right_tag_x -= tag_g.size().x;
                    ui.painter().galley(
                        pos2(right_tag_x, rect.center().y - tag_g.size().y * 0.5),
                        tag_g,
                        pal.text_muted,
                    );
                    right_tag_x -= 6.0;
                }
            }
            if ref_cnt >= 2 {
                let share_g = ui.painter().layout_no_wrap(
                    format!("x{ref_cnt}"),
                    text_font(10.0),
                    pal.accent_primary,
                );
                right_tag_x -= share_g.size().x;
                ui.painter().galley(
                    pos2(right_tag_x, rect.center().y - share_g.size().y * 0.5),
                    share_g,
                    pal.accent_primary,
                );
            }
        });
    }

    let (Some((_, first_r)), Some((_, last_r))) = (pt_row_rects.first(), pt_row_rects.last())
    else {
        return None;
    };
    let zone = Rect::from_min_max(
        pos2(first_r.left() - indent, first_r.top() - 4.0),
        pos2(last_r.right(), last_r.bottom() + 4.0),
    );
    let ptr_y = ptr_pos.map(|p| p.y);

    if let Some(ds) = *drag_state {
        match ds.kind {
            ReorderKind::GroupPoint { seg_id, .. } if seg_id == seg.id => {
                if ptr_pos.is_some_and(|p| zone.contains(p)) {
                    let target =
                        compute_drop_slot_and_paint(ui, &pt_row_rects, ptr_y, pal.accent_primary);
                    if !primary_down && drop_action.is_none() {
                        let to_idx =
                            target_index_after_remove(ds.from_idx, target, pt_row_rects.len());
                        if to_idx != ds.from_idx {
                            *drop_action = Some(PointDropAction::ReorderInGroup {
                                seg_id: seg.id,
                                from_local: ds.from_idx,
                                to_local: to_idx,
                            });
                        }
                        *drag_state = None;
                    }
                }
            }
            ReorderKind::OpenPoint(drag_pt)
            | ReorderKind::GroupPoint {
                pt_idx: drag_pt, ..
            } => {
                if drop_action.is_none()
                    && let Some(p) = ptr_pos
                    && zone.contains(p)
                {
                    // Check middle 46% of each row for Replace/Eject -> x2, else edge boundaries for Insert -> x2!
                    let mut replace_hit: Option<(usize, Rect)> = None;
                    for &(local_i, r) in &pt_row_rects {
                        let mid_band = Rect::from_min_max(
                            pos2(r.left(), r.top() + r.height() * 0.27),
                            pos2(r.right(), r.bottom() - r.height() * 0.27),
                        );
                        if mid_band.contains(p) {
                            replace_hit = Some((local_i, r));
                            break;
                        }
                    }
                    if let Some((target_local, r)) = replace_hit {
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::from(6.0),
                            Stroke::new(1.75, pal.accent_primary),
                            StrokeKind::Inside,
                        );
                        if !primary_down {
                            *drop_action = Some(PointDropAction::ReplaceInGroup {
                                target_seg_id: seg.id,
                                target_local,
                                pt_idx: drag_pt,
                            });
                            *drag_state = None;
                        }
                    } else {
                        let slot =
                            compute_drop_slot_and_paint(ui, &pt_row_rects, ptr_y, pal.accent_green);
                        if !primary_down {
                            *drop_action = Some(PointDropAction::InsertIntoGroup {
                                target_seg_id: seg.id,
                                pt_idx: drag_pt,
                                slot: Some(slot),
                            });
                            *drag_state = None;
                        }
                    }
                }
            }
        }
    }

    Some(zone)
}

fn compute_drop_slot_and_paint(
    ui: &egui::Ui,
    rows: &[(usize, Rect)],
    ptr_y: Option<f32>,
    accent: Color32,
) -> usize {
    let mut slot = rows.len();
    let mut line_y = rows.last().map(|(_, r)| r.bottom() + 1.0).unwrap_or(0.0);
    if let Some(py) = ptr_y {
        for (i, (_, r)) in rows.iter().enumerate() {
            if py < r.center().y {
                slot = i;
                line_y = r.top() - 1.5;
                break;
            }
        }
    }
    if let Some((_, first_r)) = rows.first() {
        ui.painter().line_segment(
            [pos2(first_r.left() + 4.0, line_y), pos2(first_r.right() - 4.0, line_y)],
            Stroke::new(2.0, accent),
        );
    }
    slot
}

fn target_index_after_remove(from_idx: usize, insertion_slot: usize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let adjusted = if insertion_slot > from_idx {
        insertion_slot - 1
    } else {
        insertion_slot
    };
    adjusted.min(len - 1)
}

#[allow(clippy::too_many_arguments)]
fn paint_group_header_row(
    ui: &mut egui::Ui,
    width: f32,
    id_salt: (&str, u64),
    expanded: bool,
    kind_icon: &str,
    label: &str,
    closed: bool,
    selected: bool,
    is_trash_icon: bool,
) -> (bool, egui::Response, bool, Rect) {
    let pal = active_palette(ui.ctx());
    let row_h = 28.0;
    let (row_rect, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());

    let exp_rect = Rect::from_min_size(row_rect.min, vec2(22.0, row_h));
    let rm_rect = Rect::from_min_size(pos2(row_rect.right() - 24.0, row_rect.top()), vec2(24.0, row_h));
    let body_rect = Rect::from_min_max(
        pos2(exp_rect.right(), row_rect.top()),
        pos2(rm_rect.left(), row_rect.bottom()),
    );

    let exp_resp = ui.interact(exp_rect, ui.make_persistent_id((id_salt, "exp")), Sense::click());
    let body_resp = ui.interact(body_rect, ui.make_persistent_id((id_salt, "body")), Sense::click());
    let rm_resp = ui.interact(rm_rect, ui.make_persistent_id((id_salt, "rm")), Sense::click());

    if exp_resp.hovered() || body_resp.hovered() || rm_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let hovered = exp_resp.hovered() || body_resp.hovered() || rm_resp.hovered();
    let bg = if selected {
        lerp_color(pal.surface_hover, pal.accent_primary, 0.28)
    } else if hovered {
        pal.surface_hover
    } else {
        pal.surface.gamma_multiply(0.65)
    };
    ui.painter().rect_filled(row_rect, CornerRadius::from(8.0), bg);

    if selected {
        ui.painter().rect_filled(
            Rect::from_min_size(
                pos2(row_rect.left() + 2.0, row_rect.top() + 5.0),
                vec2(3.0, row_rect.height() - 10.0),
            ),
            CornerRadius::from(1.5),
            pal.accent_primary,
        );
    }

    let caret = if expanded { icons::CARET_DOWN } else { icons::CARET_RIGHT };
    let caret_g = ui.painter().layout_no_wrap(caret.to_owned(), icon_font(11.0), pal.text_muted);
    ui.painter().galley(
        exp_rect.center() - caret_g.size() * 0.5,
        caret_g,
        pal.text_muted,
    );

    let k_col = if selected { pal.accent_primary } else { pal.text_muted };
    let k_g = ui.painter().layout_no_wrap(kind_icon.to_owned(), icon_font(12.5), k_col);
    ui.painter().galley(
        pos2(body_rect.left() + 2.0, body_rect.center().y - k_g.size().y * 0.5),
        k_g,
        k_col,
    );

    let text_x = body_rect.left() + 20.0;
    let display = if closed { format!("{label} · C") } else { label.to_owned() };
    let lbl_g = ui.painter().layout_no_wrap(display, text_font(12.0), pal.text_primary);
    let lbl_clip = Rect::from_min_max(pos2(text_x, body_rect.top()), body_rect.max);
    ui.painter().with_clip_rect(lbl_clip).galley(
        pos2(text_x, body_rect.center().y - lbl_g.size().y * 0.5),
        lbl_g,
        pal.text_primary,
    );

    let rm_icon = if is_trash_icon { icons::TRASH } else { icons::X };
    let rm_col = if rm_resp.hovered() {
        pal.accent_red
    } else {
        pal.text_muted
    };
    let rm_g = ui.painter().layout_no_wrap(rm_icon.to_owned(), icon_font(11.5), rm_col);
    ui.painter().galley(rm_rect.center() - rm_g.size() * 0.5, rm_g, rm_col);

    (exp_resp.clicked(), body_resp, rm_resp.clicked(), row_rect)
}

enum SelectedPointSplineContext {
    Segment(u64, usize),
}

fn find_selected_spline_point_context(sk: &SketchDraftSession) -> Option<SelectedPointSplineContext> {
    if sk.selection_focus != SketchSelectionFocus::Points {
        return None;
    }
    let pt_idx = sk.last_active_point?;
    for seg in &sk.data.segments {
        if seg.effective_kind().is_spline_with_handles()
            && seg.point_indices.len() >= 3
            && seg.point_indices.contains(&pt_idx)
        {
            return Some(SelectedPointSplineContext::Segment(seg.id, pt_idx));
        }
    }
    None
}

fn render_contextual_bottom_strip(
    ui: &mut egui::Ui,
    width: f32,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
    blend_req: &mut bool,
) {
    let pal = active_palette(ui.ctx());
    Frame::NONE
        .fill(pal.card_bottom.gamma_multiply(0.95))
        .corner_radius(CornerRadius::from(12.0))
        .inner_margin(Margin::same(8))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let inner_w = (width - 16.0).max(100.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.y = 6.0;

            let sel_edges = sk.selected_edge_refs();
            let total_curve_picks = sel_edges.len() + sk.selected_external_blends.len();
            if total_curve_picks >= 2 && sk.selection_focus != SketchSelectionFocus::Points {
                ui.label(
                    egui::RichText::new(format!("{total_curve_picks} CURVES SELECTED"))
                        .font(text_font(10.5))
                        .strong()
                        .color(pal.text_muted),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    if total_curve_picks == 2
                        && ShredderPillButton::new("Blend Curves")
                            .accent(ShredderAccent::Green)
                            .height(26.0)
                            .show(ui)
                            .clicked()
                    {
                        *blend_req = true;
                    }
                    if !sel_edges.is_empty()
                        && ShredderPillButton::new("Construction (X)")
                            .accent(ShredderAccent::Blue)
                            .height(26.0)
                            .show(ui)
                            .clicked()
                        && let Some(msg) = sk.toggle_selected_construction()
                    {
                        *toast_msg = Some((msg.to_owned(), ShredderAccent::Blue));
                    }
                });
            } else {
                match sk.selection_focus {
                SketchSelectionFocus::Group(gid) => {
                    if let Some(seg_snap) = sk.data.segments.iter().find(|s| s.id == gid).cloned() {
                        let pt_count = seg_snap.point_indices.len();
                        let eff_kind = seg_snap.effective_kind();
                        let mut k_idx = eff_kind.group_dropdown_index(pt_count);
                        let prev_k = k_idx;
                        let mut closed = seg_snap.closed;
                        let can_close = eff_kind.supports_closed() && pt_count >= 3;
                        let enabled_opts = CurvePrimitiveKind::group_dropdown_enabled(pt_count);

                        ui.label(
                            egui::RichText::new(format!("GROUP SETTINGS · {pt_count} PT(S)"))
                                .font(text_font(10.5))
                                .strong()
                                .color(pal.text_muted),
                        );

                        ui.horizontal(|ui| {
                            ui.set_width(inner_w);
                            let drop_w = (inner_w - 86.0).max(88.0);
                            ui.push_id(gid, |ui| {
                                ShredderDropdown::new(
                                    "ctx_group_shape",
                                    &mut k_idx,
                                    CurvePrimitiveKind::GROUP_DROPDOWN_LABELS,
                                )
                                .width(drop_w)
                                .height(26.0)
                                .option_enabled(&enabled_opts)
                                .placement(DropdownPlacement::Below)
                                .show(ui);
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ShredderCheckbox::new(&mut closed, "Closed")
                                    .box_size(16.0)
                                    .enabled(can_close)
                                    .show(ui)
                                    .changed()
                                {
                                    sk.data.toggle_segment_closed(gid);
                                }
                            });
                        });

                        if k_idx != prev_k
                            && let Some(&next_kind) =
                                CurvePrimitiveKind::GROUP_DROPDOWN_KINDS.get(k_idx)
                        {
                            sk.data.change_segment_kind(gid, next_kind);
                            sk.data
                                .ensure_segment_plane_normal(gid, sk.active_workplane.normal());
                        }

                        if eff_kind == CurvePrimitiveKind::BezierNurbs {
                            let max_d = (pt_count.saturating_sub(1).clamp(1, 12)) as f32;
                            let mut deg_f = seg_snap.effective_bezier_degree() as f32;
                            ui.horizontal(|ui| {
                                ui.set_width(inner_w);
                                let deg_w = (inner_w - 78.0).max(54.0);
                                if ShredderNumberField::new(&mut deg_f)
                                    .prefix("Deg ")
                                    .unit("")
                                    .range(1.0, 12.0)
                                    .speed(0.06)
                                    .decimals(0)
                                    .width(deg_w)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                    && let Some(seg) =
                                        sk.data.segments.iter_mut().find(|s| s.id == gid)
                                {
                                    seg.auto_degree = false;
                                    seg.bezier_degree = (deg_f.round() as usize).clamp(1, 12);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ShredderPillButton::new("Auto Deg")
                                        .accent(ShredderAccent::Blue)
                                        .selected(seg_snap.auto_degree)
                                        .height(24.0)
                                        .show(ui)
                                        .clicked()
                                        && let Some(seg) =
                                            sk.data.segments.iter_mut().find(|s| s.id == gid)
                                    {
                                        seg.auto_degree = !seg.auto_degree;
                                        if seg.auto_degree {
                                            seg.bezier_degree = max_d as usize;
                                        }
                                    }
                                });
                            });
                        } else if eff_kind == CurvePrimitiveKind::BSplineNurbs {
                            let max_d = pt_count.saturating_sub(1).max(1) as f32;
                            let mut deg_f = seg_snap.effective_nurbs_degree() as f32;
                            ui.horizontal(|ui| {
                                ui.set_width(inner_w);
                                let deg_w = (inner_w - 78.0).max(54.0);
                                if ShredderNumberField::new(&mut deg_f)
                                    .prefix("Deg ")
                                    .unit("")
                                    .range(1.0, max_d)
                                    .speed(0.06)
                                    .decimals(0)
                                    .width(deg_w)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                    && let Some(seg) =
                                        sk.data.segments.iter_mut().find(|s| s.id == gid)
                                {
                                    seg.auto_degree = false;
                                    seg.nurbs_degree =
                                        (deg_f.round() as usize).clamp(1, max_d as usize);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ShredderPillButton::new("Auto Deg")
                                        .accent(ShredderAccent::Blue)
                                        .selected(seg_snap.auto_degree)
                                        .height(24.0)
                                        .show(ui)
                                        .clicked()
                                        && let Some(seg) =
                                            sk.data.segments.iter_mut().find(|s| s.id == gid)
                                    {
                                        seg.auto_degree = !seg.auto_degree;
                                        if seg.auto_degree {
                                            seg.nurbs_degree = max_d as usize;
                                        }
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.set_width(inner_w);
                                let k_w = (inner_w - 86.0).max(54.0);
                                render_knot_editor_row(ui, k_w, gid, sk, toast_msg);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ShredderPillButton::new("Auto Knots")
                                        .accent(ShredderAccent::Blue)
                                        .selected(seg_snap.nurbs_knots.is_empty())
                                        .height(24.0)
                                        .show(ui)
                                        .clicked()
                                        && let Some(seg) =
                                            sk.data.segments.iter_mut().find(|s| s.id == gid)
                                    {
                                        seg.nurbs_knots.clear();
                                    }
                                });
                            });
                        }

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                            if ShredderPillButton::new("Construction (X)")
                                .accent(ShredderAccent::Blue)
                                .selected(seg_snap.is_construction)
                                .height(22.0)
                                .show(ui)
                                .clicked()
                                && let Some(msg) = sk.toggle_selected_construction()
                            {
                                *toast_msg = Some((msg.to_owned(), ShredderAccent::Blue));
                            }
                            if sk.split_candidate_from_selection().is_some()
                                && ShredderPillButton::new("Mark Split")
                                    .accent(ShredderAccent::Green)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                            {
                                match sk.create_split_from_selection(Vec3::Z) {
                                    Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                    Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                                }
                            }
                            if sk.has_split_mark_on_selection()
                                && ShredderPillButton::new("Remove Mark")
                                    .accent(ShredderAccent::Red)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                && let Some(m) = sk.remove_split_marks_from_selection()
                            {
                                *toast_msg = Some((m, ShredderAccent::Blue));
                            }
                        });
                    } else {
                        sk.selection_focus = SketchSelectionFocus::None;
                    }
                }
                SketchSelectionFocus::Chain(_) => {
                    sk.selection_focus = SketchSelectionFocus::None;
                }
                SketchSelectionFocus::Points => {
                    let active_pi = sk
                        .last_active_point
                        .or_else(|| sk.selected_points.last().copied());
                    if let Some(pi) = active_pi
                        && pi < sk.data.points.len()
                    {
                        let hdr = if sk.selected_points.len() >= 2 {
                            format!("{} PTS · ACTIVE PT {}", sk.selected_points.len(), pi + 1)
                        } else if sk.data.is_point_pinned(pi) {
                            format!("PINNED POINT {} (SLIDE)", pi + 1)
                        } else {
                            format!("POINT {}", pi + 1)
                        };
                        ui.label(
                            egui::RichText::new(hdr)
                                .font(text_font(10.5))
                                .strong()
                                .color(pal.text_muted),
                        );

                        render_point_xyzw_fields(ui, inner_w, sk, pi);

                        if let Some(ctx_pt) = find_selected_spline_point_context(sk) {
                            render_spline_handle_mode_pills(ui, sk, ctx_pt, toast_msg);
                        }

                        let can_split = sk.split_candidate_from_selection().is_some();
                        let has_mark = sk.has_split_mark_on_selection();
                        let two_edges = (sk.selected_points.len() == 2)
                            .then(|| {
                                sk.data.find_two_edges_for_points(
                                    sk.selected_points[0],
                                    sk.selected_points[1],
                                    Vec3::Z,
                                    0.35,
                                )
                            })
                            .flatten();
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                            if sk.selected_points.len() >= 2
                                && ShredderPillButton::new("Group (J)")
                                    .accent(ShredderAccent::Blue)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                            {
                                match sk.group_selection() {
                                    Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        *toast_msg =
                                            Some((err.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if sk.selected_points.len() >= 2
                                && ShredderPillButton::new("Coincident (C)")
                                    .icon(icons::LINK)
                                    .accent(ShredderAccent::Green)
                                    .height(24.0)
                                    .show(ui)
                                    .on_hover_text("FreeCAD Coincident (C / M) · Keeps vertices locked together parametrically")
                                    .clicked()
                            {
                                match sk.apply_coincident_from_selection() {
                                    Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        *toast_msg =
                                            Some((err.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if (sk.selected_points.len() == 2 || !sk.selected_straight_anchor_pairs().is_empty())
                                && ShredderPillButton::new("H")
                                    .accent(ShredderAccent::Red)
                                    .height(24.0)
                                    .show(ui)
                                    .on_hover_text("Local Horizontal Constraint (H)")
                                    .clicked()
                            {
                                match sk.apply_horizontal_from_selection() {
                                    Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        *toast_msg =
                                            Some((err.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if (sk.selected_points.len() == 2 || !sk.selected_straight_anchor_pairs().is_empty())
                                && ShredderPillButton::new("V")
                                    .accent(ShredderAccent::Green)
                                    .height(24.0)
                                    .show(ui)
                                    .on_hover_text("Local Vertical Constraint (V)")
                                    .clicked()
                            {
                                match sk.apply_vertical_from_selection() {
                                    Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        *toast_msg =
                                            Some((err.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if !sk.selected_points.is_empty()
                                && !sk.effective_selected_edge_targets().is_empty()
                                && ShredderPillButton::new("Edge Fix (O)")
                                    .icon(icons::LINE_SEGMENTS)
                                    .accent(ShredderAccent::Blue)
                                    .height(24.0)
                                    .show(ui)
                                    .on_hover_text("Bilateral Edge Fix (O) · Point slides along edge(s)/curve(s)")
                                    .clicked()
                            {
                                match sk.apply_edge_fix_from_selection(None) {
                                    Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                                    Err(err) => {
                                        *toast_msg =
                                            Some((err.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if can_split
                                && ShredderPillButton::new("Mark Split")
                                    .accent(ShredderAccent::Green)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                            {
                                match sk.create_split_from_selection(Vec3::Z) {
                                    Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                    Err(e) => {
                                        *toast_msg =
                                            Some((e.to_owned(), ShredderAccent::Blue));
                                    }
                                }
                            }
                            if has_mark
                                && ShredderPillButton::new("Remove Mark")
                                    .accent(ShredderAccent::Red)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                                && let Some(m) = sk.remove_split_marks_from_selection()
                            {
                                *toast_msg = Some((m, ShredderAccent::Blue));
                            }
                            let can_blend_pts = two_edges.is_some()
                                || sk.selected_points.len() == 2
                                || !sk.selected_external_blends.is_empty();
                            if can_blend_pts
                                && ShredderPillButton::new("Blend Curves")
                                    .accent(ShredderAccent::Green)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                            {
                                *blend_req = true;
                            }
                        });
                    }
                    if !sk.selected_external_blends.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "CROSS-SKETCH REFS ({})",
                                sk.selected_external_blends.len()
                            ))
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                        );
                        let ext_names: Vec<String> = sk
                            .selected_external_blends
                            .iter()
                            .enumerate()
                            .map(|(i, p)| format!("{}. {}", i + 1, p.ext_ref.sketch_name))
                            .collect();
                        ui.label(
                            egui::RichText::new(ext_names.join("  ->  "))
                                .font(text_font(11.0))
                                .color(pal.text_primary),
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                            if (sk.selected_external_blends.len() >= 2
                                || !sk.selected_points.is_empty()
                                || !sel_edges.is_empty())
                                && ShredderPillButton::new("Blend Curves")
                                    .accent(ShredderAccent::Green)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                            {
                                *blend_req = true;
                            }
                            if ShredderPillButton::new("Clear Refs")
                                .accent(ShredderAccent::Blue)
                                .height(24.0)
                                .show(ui)
                                .clicked()
                            {
                                sk.selected_external_blends.clear();
                            }
                        });
                    }
                }
                SketchSelectionFocus::Handle => {
                    if let Some(sh) = sk.selected_handle
                        && let Some((_, mut off, _)) = selected_bezier_handle_world(sk)
                    {
                        let side_lbl = if sh.is_out { "Out" } else { "In" };
                        ui.label(
                            egui::RichText::new(format!(
                                "HANDLE ({side_lbl}) · POINT {}",
                                sh.point_idx + 1
                            ))
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                        );

                        if let HandleTarget::Segment(sid) = sh.target {
                            render_spline_handle_mode_pills(
                                ui,
                                sk,
                                SelectedPointSplineContext::Segment(sid, sh.point_idx),
                                toast_msg,
                            );
                        }

                        let half_w = ((inner_w - 6.0) * 0.5).floor().max(54.0);
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            changed |= ShredderNumberField::new(&mut off.x)
                                .prefix("dX ")
                                .unit("mm")
                                .speed(0.02)
                                .decimals(2)
                                .width(half_w)
                                .height(26.0)
                                .show(ui)
                                .changed();
                            changed |= ShredderNumberField::new(&mut off.y)
                                .prefix("dY ")
                                .unit("mm")
                                .speed(0.02)
                                .decimals(2)
                                .width(half_w)
                                .height(26.0)
                                .show(ui)
                                .changed();
                        });
                        ui.horizontal(|ui| {
                            changed |= ShredderNumberField::new(&mut off.z)
                                .prefix("dZ ")
                                .unit("mm")
                                .speed(0.02)
                                .decimals(2)
                                .width(half_w)
                                .height(26.0)
                                .show(ui)
                                .changed();
                        });
                        if changed {
                            sk.data
                                .apply_handle_drag(sh.target, sh.point_idx, sh.is_out, off, false);
                            sk.data.sync_pinned_points(Vec3::Z);
                        }
                    } else {
                        sk.selection_focus = SketchSelectionFocus::None;
                    }
                }
                SketchSelectionFocus::Blend(bid) => {
                    render_blend_strip(ui, inner_w, bid, sk, toast_msg);
                }
                SketchSelectionFocus::Trim(_) => {
                    sk.selection_focus = SketchSelectionFocus::None;
                }
                SketchSelectionFocus::Split(sid) => {
                    render_split_strip(ui, inner_w, sid, None, sk, toast_msg);
                }
                SketchSelectionFocus::SplitPiece {
                    split_id,
                    piece_idx,
                } => {
                    render_split_strip(ui, inner_w, split_id, Some(piece_idx), sk, toast_msg);
                }
                SketchSelectionFocus::Constraint(_) | SketchSelectionFocus::None => {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new("Select a group, point, or handle")
                                .font(text_font(11.5))
                                .color(pal.text_muted),
                        );
                    });
                }
            }
            }
        });
}

fn selected_conic_seg_id(sk: &SketchDraftSession) -> Option<u64> {
    for &gid in &sk.selected_group_ids {
        if sk.data.segments.iter().any(|s| {
            s.id == gid && matches!(s.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
        }) {
            return Some(gid);
        }
    }
    let anchor_pt = sk
        .selected_anchors
        .first()
        .and_then(|a| a.point_idx())
        .or_else(|| sk.selected_points.first().copied())?;
    sk.data.segments.iter().find_map(|s| {
        (matches!(s.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
            && s.point_indices.contains(&anchor_pt))
        .then_some(s.id)
    })
}

fn render_sketch_offset_and_mirror_strip(
    ui: &mut egui::Ui,
    width: f32,
    sk: &mut SketchDraftSession,
    scene_planes: &[(String, DatumPlaneData, bool)],
    toast_msg: &mut Option<(String, ShredderAccent)>,
    queued_actions: &mut Vec<CadObjectAction>,
) {
    let pal = active_palette(ui.ctx());
    Frame::NONE
        .fill(pal.card_bottom.gamma_multiply(0.95))
        .corner_radius(CornerRadius::from(12.0))
        .inner_margin(Margin::same(8))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let inner_w = (width - 16.0).max(100.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.y = 6.0;

            ui.label(
                egui::RichText::new("OFFSET & MIRROR SKETCH")
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            );

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ShredderNumberField::new(&mut sk.offset_distance)
                    .prefix("Offset ")
                    .unit("mm")
                    .range(-500.0, 500.0)
                    .speed(0.03)
                    .decimals(2)
                    .width((inner_w * 0.56).max(86.0))
                    .height(24.0)
                    .show(ui);
                ShredderCheckbox::new(&mut sk.offset_thickness, "Thickness")
                    .box_size(16.0)
                    .show(ui)
                    .on_hover_text("Create bidirectional ±Offset wall curves");
            });

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                if ShredderPillButton::new("Corner: Sharp")
                    .accent(ShredderAccent::Blue)
                    .selected(sk.offset_corner_style == OffsetCornerStyle::Sharp)
                    .height(24.0)
                    .show(ui)
                    .clicked()
                {
                    sk.offset_corner_style = OffsetCornerStyle::Sharp;
                }
                if ShredderPillButton::new("Corner: Arc")
                    .accent(ShredderAccent::Blue)
                    .selected(sk.offset_corner_style == OffsetCornerStyle::Arc)
                    .height(24.0)
                    .show(ui)
                    .clicked()
                {
                    sk.offset_corner_style = OffsetCornerStyle::Arc;
                }
                let btn_lbl = if sk.offset_thickness {
                    "Apply Thickness"
                } else {
                    "Apply Offset"
                };
                if ShredderPillButton::new(btn_lbl)
                    .icon(icons::PLUS)
                    .accent(ShredderAccent::Green)
                    .height(24.0)
                    .show(ui)
                    .on_hover_text("Offset selected curve (or sketch) using Circle plane, Sketch plane, or active View plane")
                    .clicked()
                {
                    let view_n = sk
                        .data
                        .support
                        .frame()
                        .map(|(_, _, _, n)| n)
                        .unwrap_or_else(|| {
                            if sk.active_workplane != WorkplaneKind::Free3D {
                                sk.active_workplane.normal()
                            } else {
                                sk.last_view_normal
                            }
                        });
                    match sk.apply_offset(view_n) {
                        Ok(msg) => *toast_msg = Some((msg, ShredderAccent::Green)),
                        Err(err) => *toast_msg = Some((err.to_owned(), ShredderAccent::Blue)),
                    }
                }
            });

            shredder_divider(ui);

            let mut mirror_planes: Vec<(String, MirrorPlaneSpec)> = vec![
                ("XY".to_owned(), MirrorPlaneSpec::XY),
                ("YZ".to_owned(), MirrorPlaneSpec::YZ),
                ("XZ".to_owned(), MirrorPlaneSpec::XZ),
            ];
            for (pname, pdata, _) in scene_planes {
                let (o, _, _, n) = pdata.world_axes();
                mirror_planes.push((
                    pname.clone(),
                    MirrorPlaneSpec::CustomPlane {
                        plane_name: pname.clone(),
                        origin: o.to_array(),
                        normal: n.to_array(),
                        plane_uid: (pdata.uid != 0).then_some(pdata.uid),
                    },
                ));
            }
            let max_mp = mirror_planes.len().saturating_sub(1);
            if sk.mirror_plane_idx > max_mp {
                sk.mirror_plane_idx = 0;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                ui.label(
                    egui::RichText::new("Mirror:")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
                for (idx, (lbl, _)) in mirror_planes.iter().enumerate() {
                    if ShredderPillButton::new(lbl)
                        .accent(ShredderAccent::Blue)
                        .selected(sk.mirror_plane_idx == idx)
                        .height(24.0)
                        .show(ui)
                        .clicked()
                    {
                        sk.mirror_plane_idx = idx;
                    }
                }
            });

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                ShredderCheckbox::new(&mut sk.mirror_dependent, "Dependent")
                    .box_size(16.0)
                    .show(ui)
                    .on_hover_text("Dependent tracks source sketch edits automatically; Independent is an editable copy");
                if ShredderPillButton::new("Create Mirror Sketch")
                    .icon(icons::PARALLELOGRAM)
                    .accent(ShredderAccent::Green)
                    .height(24.0)
                    .show(ui)
                    .clicked()
                {
                    let (_, spec) = mirror_planes[sk.mirror_plane_idx].clone();
                    queued_actions.push(CadObjectAction::CreateMirrorSketch {
                        source: sk.editing_entity,
                        plane: spec,
                        dependent: sk.mirror_dependent,
                    });
                }
            });

            if let Some(ref mut mspec) = sk.data.mirror_source {
                ui.horizontal(|ui| {
                    let (lbl, icon, acc) = if mspec.dependent {
                        ("Linked Mirror (Dependent)", icons::LINK, ShredderAccent::Green)
                    } else {
                        ("Unlinked Mirror (Independent)", icons::LINK_BREAK, ShredderAccent::Blue)
                    };
                    if ShredderPillButton::new(lbl)
                        .icon(icon)
                        .accent(acc)
                        .selected(mspec.dependent)
                        .height(24.0)
                        .show(ui)
                        .clicked()
                    {
                        mspec.dependent = !mspec.dependent;
                    }
                });
            }

            shredder_divider(ui);

            // Linear Array
            ui.label(
                egui::RichText::new("Linear Array")
                    .font(text_font(11.0))
                    .strong()
                    .color(pal.text_primary),
            );
            let third_w = ((inner_w - 12.0) / 3.0).floor().max(44.0);
            let mut lin_cnt = sk.array_linear_count as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new("Count")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
                if ShredderNumberField::new(&mut lin_cnt)
                    .unit("")
                    .range(2.0, 64.0)
                    .speed(0.12)
                    .decimals(0)
                    .width(68.0)
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    sk.array_linear_count = (lin_cnt.round() as i32).clamp(2, 64);
                }
                if ShredderPillButton::new("Create Linear")
                    .icon(icons::SQUARES_FOUR)
                    .accent(ShredderAccent::Green)
                    .height(26.0)
                    .show(ui)
                    .clicked()
                {
                    queued_actions.push(CadObjectAction::CreateLinearArray {
                        source: sk.editing_entity,
                        count: sk.array_linear_count.clamp(2, 64) as usize,
                        step: Vec3::from_array(sk.array_linear_step),
                    });
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ShredderNumberField::new(&mut sk.array_linear_step[0])
                    .prefix("dX ")
                    .unit("m")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
                ShredderNumberField::new(&mut sk.array_linear_step[1])
                    .prefix("dY ")
                    .unit("m")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
                ShredderNumberField::new(&mut sk.array_linear_step[2])
                    .prefix("dZ ")
                    .unit("m")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
            });

            shredder_divider(ui);

            // Polar Array
            ui.label(
                egui::RichText::new("Polar Array")
                    .font(text_font(11.0))
                    .strong()
                    .color(pal.text_primary),
            );
            let mut pol_cnt = sk.array_polar_count as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ShredderNumberField::new(&mut pol_cnt)
                    .prefix("N ")
                    .unit("")
                    .range(2.0, 64.0)
                    .speed(0.12)
                    .decimals(0)
                    .width(((inner_w - 6.0) * 0.42).max(58.0))
                    .height(26.0)
                    .show(ui)
                    .changed()
                {
                    sk.array_polar_count = (pol_cnt.round() as i32).clamp(2, 64);
                }
                ShredderNumberField::new(&mut sk.array_polar_angle_deg)
                    .unit("°")
                    .range(-360.0, 360.0)
                    .speed(1.0)
                    .decimals(1)
                    .width(((inner_w - 6.0) * 0.56).max(66.0))
                    .height(26.0)
                    .show(ui);
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                ui.label(
                    egui::RichText::new("Axis:")
                        .font(text_font(10.5))
                        .color(pal.text_muted),
                );
                for (ax_idx, ax_lbl) in ["X", "Y", "Z"].iter().enumerate() {
                    if ShredderPillButton::new(ax_lbl)
                        .accent(ShredderAccent::Blue)
                        .selected(sk.array_polar_axis_idx == ax_idx)
                        .height(24.0)
                        .show(ui)
                        .clicked()
                    {
                        sk.array_polar_axis_idx = ax_idx;
                    }
                }
                if ShredderPillButton::new("Create Polar")
                    .icon(icons::SPIRAL)
                    .accent(ShredderAccent::Green)
                    .height(24.0)
                    .show(ui)
                    .clicked()
                {
                    let axis = match sk.array_polar_axis_idx {
                        0 => Vec3::X,
                        1 => Vec3::Y,
                        _ => Vec3::Z,
                    };
                    queued_actions.push(CadObjectAction::CreatePolarArray {
                        source: sk.editing_entity,
                        count: sk.array_polar_count.clamp(2, 64) as usize,
                        total_angle_deg: sk.array_polar_angle_deg,
                        axis,
                        center: Vec3::from_array(sk.array_polar_center),
                    });
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ShredderNumberField::new(&mut sk.array_polar_center[0])
                    .prefix("Cx ")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
                ShredderNumberField::new(&mut sk.array_polar_center[1])
                    .prefix("Cy ")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
                ShredderNumberField::new(&mut sk.array_polar_center[2])
                    .prefix("Cz ")
                    .speed(0.05)
                    .decimals(2)
                    .width(third_w)
                    .height(26.0)
                    .show(ui);
            });
        });
}

fn render_point_xyzw_fields(
    ui: &mut egui::Ui,
    inner_w: f32,
    sk: &mut SketchDraftSession,
    pi: usize,
) {
    let Some(old_arr) = sk.data.points.get(pi).copied() else {
        return;
    };
    let mut x = old_arr[0];
    let mut y = old_arr[1];
    let mut z = old_arr[2];
    let is_pinned = sk.data.is_point_pinned(pi);
    let blend_ep = sk.data.find_blend_endpoint_owner(pi);
    let mut pin_t = if is_pinned {
        sk.data.point_pins.get(&pi).map(|p| p.t).unwrap_or(0.5)
    } else {
        sk.data.blend_endpoint_t(pi).unwrap_or(0.5)
    };
    let mut w = sk.data.point_weight(pi);

    let half_w = ((inner_w - 6.0) * 0.5).floor().max(54.0);
    let mut xyz_changed = false;
    let mut t_changed = false;
    let mut w_changed = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        xyz_changed |= ShredderNumberField::new(&mut x)
            .prefix("X ")
            .unit("mm")
            .speed(0.02)
            .decimals(2)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed();
        xyz_changed |= ShredderNumberField::new(&mut y)
            .prefix("Y ")
            .unit("mm")
            .speed(0.02)
            .decimals(2)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed();
    });

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        xyz_changed |= ShredderNumberField::new(&mut z)
            .prefix("Z ")
            .unit("mm")
            .speed(0.02)
            .decimals(2)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed();
        if is_pinned || blend_ep.is_some() {
            t_changed |= ShredderNumberField::new(&mut pin_t)
                .prefix("t ")
                .unit("")
                .range(0.0, 1.0)
                .speed(0.005)
                .decimals(3)
                .width(half_w)
                .height(26.0)
                .show(ui)
                .changed();
        } else {
            w_changed |= ShredderNumberField::new(&mut w)
                .prefix("W ")
                .unit("")
                .range(0.05, 50.0)
                .speed(0.05)
                .decimals(2)
                .width(half_w)
                .height(26.0)
                .show(ui)
                .changed();
        }
    });

    if xyz_changed {
        let next_pos = sk.data.support.project_point(Vec3::new(x, y, z));
        if is_pinned {
            sk.data.slide_pinned_point(pi, next_pos, Vec3::Z);
        } else if blend_ep.is_some() {
            sk.data.slide_blend_endpoint(pi, next_pos, Vec3::Z);
        } else {
            let delta = next_pos - Vec3::from_array(old_arr);
            let sel_pts = sk.selected_points.clone();
            for s_idx in sel_pts {
                if !sk.data.is_point_pinned(s_idx)
                    && sk.data.find_blend_endpoint_owner(s_idx).is_none()
                    && let Some(slot) = sk.data.points.get_mut(s_idx)
                {
                    let moved = sk
                        .data
                        .support
                        .project_point(Vec3::from_array(*slot) + delta);
                    *slot = moved.to_array();
                }
            }
            if !sk.selected_points.contains(&pi)
                && let Some(slot) = sk.data.points.get_mut(pi)
            {
                *slot = next_pos.to_array();
            }
        }
        sk.data.sync_pinned_points(Vec3::Z);
    } else if t_changed {
        if is_pinned {
            if let Some(pin) = sk.data.point_pins.get_mut(&pi) {
                pin.t = pin_t.clamp(0.0, 1.0);
            }
        } else if let Some((bid, is_b)) = blend_ep
            && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
        {
            let tc = pin_t.clamp(0.0, 1.0);
            if is_b {
                bl.t_b = tc;
            } else {
                bl.t_a = tc;
            }
        }
        sk.data.sync_pinned_points(Vec3::Z);
    }

    if w_changed {
        let sel_pts = sk.selected_points.clone();
        if sel_pts.is_empty() {
            sk.data.set_point_weight(pi, w);
        } else {
            for s_idx in sel_pts {
                sk.data.set_point_weight(s_idx, w);
            }
        }
    }
}

fn render_spline_handle_mode_pills(
    ui: &mut egui::Ui,
    sk: &mut SketchDraftSession,
    ctx_pt: SelectedPointSplineContext,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let cur_mode = match ctx_pt {
        SelectedPointSplineContext::Segment(sid, pi) => sk
            .data
            .segments
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.handle_mode_for(pi))
            .unwrap_or(BezierHandleMode::Auto),
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for &mode in BezierHandleMode::ALL {
            if ShredderPillButton::new(mode.label())
                .accent(ShredderAccent::Blue)
                .selected(cur_mode == mode)
                .height(24.0)
                .show(ui)
                .clicked()
            {
                let sel_pts = sk.selected_points.clone();
                match ctx_pt {
                    SelectedPointSplineContext::Segment(sid, pi) => {
                        if sel_pts.is_empty() {
                            sk.data.set_segment_point_handle_mode(sid, pi, mode);
                        } else {
                            for s_pi in sel_pts {
                                sk.data.set_segment_point_handle_mode(sid, s_pi, mode);
                            }
                        }
                    }
                }
                sk.data.sync_pinned_points(Vec3::Z);
                *toast_msg = Some((
                    format!("Handle: {}", mode.label()),
                    ShredderAccent::Blue,
                ));
            }
        }
    });
}

fn render_knot_editor_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    gid: u64,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let Some(seg_snap) = sk.data.segments.iter().find(|s| s.id == gid).cloned() else {
        return;
    };
    let active_knots = seg_snap.active_nurbs_knots();
    let expected_len = active_knots.len();
    let buf_id = Id::new(("nurbs_knots_edit_buf", gid));
    let (mut last_knots, mut buf) = ui.ctx().data_mut(|d| {
        d.get_temp::<(Vec<f32>, String)>(buf_id)
            .unwrap_or_else(|| (Vec::new(), String::new()))
    });
    if last_knots != active_knots {
        buf = format_knots_list(&active_knots);
        last_knots = active_knots;
    }

    let resp = ShredderTextField::new(&mut buf)
        .placeholder("Knots (comma separated)")
        .label("K")
        .width(inner_w)
        .height(26.0)
        .show(ui);

    let commit = resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter));
    if commit {
        if buf.trim().is_empty() {
            if let Some(seg) = sk.data.segments.iter_mut().find(|s| s.id == gid) {
                seg.nurbs_knots.clear();
                last_knots = seg.active_nurbs_knots();
                buf = format_knots_list(&last_knots);
            }
        } else if let Some(parsed) = parse_knots_str(&buf) {
            if parsed.len() == expected_len {
                if let Some(seg) = sk.data.segments.iter_mut().find(|s| s.id == gid) {
                    seg.nurbs_knots = parsed;
                    last_knots = seg.active_nurbs_knots();
                    buf = format_knots_list(&last_knots);
                }
            } else {
                *toast_msg = Some((
                    format!("Need {expected_len} non-decreasing knots"),
                    ShredderAccent::Blue,
                ));
                buf = format_knots_list(&last_knots);
            }
        }
    }

    ui.ctx()
        .data_mut(|d| d.insert_temp(buf_id, (last_knots, buf)));
}

fn render_blend_strip(
    ui: &mut egui::Ui,
    inner_w: f32,
    bid: u64,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    let Some(bl_snap) = sk.data.blends.iter().find(|b| b.id == bid).cloned() else {
        sk.selection_focus = SketchSelectionFocus::None;
        return;
    };
    ui.horizontal(|ui| {
        ui.set_width(inner_w);
        ui.label(
            egui::RichText::new(format!(
                "BLEND · G{} / G{}",
                bl_snap.continuity_a, bl_snap.continuity_b
            ))
            .font(text_font(10.5))
            .strong()
            .color(pal.text_muted),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ShredderPillButton::new("Delete")
                .accent(ShredderAccent::Red)
                .height(20.0)
                .show(ui)
                .clicked()
                && sk.data.ungroup_blend(bid)
            {
                sk.clear_selection();
                *toast_msg = Some(("Blend deleted".to_owned(), ShredderAccent::Blue));
            }
        });
    });

    // Endpoint 1 -> Endpoint 2 position sliders (0% .. 100%)
    let mut end1_pct = (bl_snap.t_a * 100.0).clamp(0.0, 100.0);
    let end1_txt = format!("{:.0}%", end1_pct);
    if ShredderSlider::new(&mut end1_pct, 0.0..=100.0)
        .width(inner_w)
        .height(20.0)
        .readouts("Endpoint 1", end1_txt)
        .show(ui)
        .changed()
        && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
    {
        bl.t_a = (end1_pct / 100.0).clamp(0.0, 1.0);
        sk.data.sync_pinned_points(Vec3::Z);
    }

    let mut end2_pct = (bl_snap.t_b * 100.0).clamp(0.0, 100.0);
    let end2_txt = format!("{:.0}%", end2_pct);
    if ShredderSlider::new(&mut end2_pct, 0.0..=100.0)
        .width(inner_w)
        .height(20.0)
        .readouts("Endpoint 2", end2_txt)
        .show(ui)
        .changed()
        && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
    {
        bl.t_b = (end2_pct / 100.0).clamp(0.0, 1.0);
        sk.data.sync_pinned_points(Vec3::Z);
    }

    let half_w = ((inner_w - 6.0) * 0.5).floor().max(54.0);
    let mut ga_f = bl_snap.continuity_a as f32;
    let mut la = bl_snap.length_a;
    ui.horizontal(|ui| {
        ui.set_width(inner_w);
        ui.spacing_mut().item_spacing.x = 6.0;
        if ShredderNumberField::new(&mut ga_f)
            .prefix("G1 ")
            .unit("")
            .range(0.0, 6.0)
            .speed(0.06)
            .decimals(0)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed()
            && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
        {
            bl.continuity_a = (ga_f.round() as usize).clamp(0, 6);
        }
        if ShredderNumberField::new(&mut la)
            .prefix("L1 ")
            .unit("mm")
            .range(-50.0, 50.0)
            .speed(0.02)
            .decimals(2)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed()
            && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
        {
            bl.length_a = la.clamp(-50.0, 50.0);
        }
    });

    let mut gb_f = bl_snap.continuity_b as f32;
    let mut lb = bl_snap.length_b;
    ui.horizontal(|ui| {
        ui.set_width(inner_w);
        ui.spacing_mut().item_spacing.x = 6.0;
        if ShredderNumberField::new(&mut gb_f)
            .prefix("G2 ")
            .unit("")
            .range(0.0, 6.0)
            .speed(0.06)
            .decimals(0)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed()
            && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
        {
            bl.continuity_b = (gb_f.round() as usize).clamp(0, 6);
        }
        if ShredderNumberField::new(&mut lb)
            .prefix("L2 ")
            .unit("mm")
            .range(-50.0, 50.0)
            .speed(0.02)
            .decimals(2)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed()
            && let Some(bl) = sk.data.blends.iter_mut().find(|b| b.id == bid)
        {
            bl.length_b = lb.clamp(-50.0, 50.0);
        }
    });
    if ShredderPillButton::new("Construction (X)")
        .accent(ShredderAccent::Blue)
        .selected(bl_snap.is_construction)
        .height(22.0)
        .show(ui)
        .clicked()
        && let Some(msg) = sk.toggle_selected_construction()
    {
        *toast_msg = Some((msg.to_owned(), ShredderAccent::Blue));
    }
}

fn render_split_strip(
    ui: &mut egui::Ui,
    inner_w: f32,
    sid: u64,
    focused_piece: Option<usize>,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    let Some(sp_snap) = sk.data.splits.iter().find(|s| s.id == sid).cloned() else {
        sk.selection_focus = SketchSelectionFocus::None;
        return;
    };
    let fallback_n = sk.last_view_normal;
    let (total_len, piece_lens) = sk.data.split_piece_lengths(sid, fallback_n);
    let n_pcs = piece_lens.len().max(sp_snap.marks.len() + 1);
    let hdr = if let Some(pi) = focused_piece {
        format!("SPLIT PIECE {} / {}  ·  TOTAL {:.2}", pi + 1, n_pcs, total_len)
    } else {
        format!("SPLIT CURVE  ·  {n_pcs} PIECES  ·  {:.2}", total_len)
    };
    ui.label(
        egui::RichText::new(hdr)
            .font(text_font(10.5))
            .strong()
            .color(pal.text_muted),
    );

    // 1. Quick Equal N-Split + Knife Tool row
    if let Some(host) = sp_snap.host {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.label(
                egui::RichText::new("Equal:")
                    .font(text_font(10.5))
                    .color(pal.text_muted),
            );
            for count in [2usize, 3, 4, 5] {
                if ShredderPillButton::new(&format!("{count}×"))
                    .accent(ShredderAccent::Blue)
                    .selected(n_pcs == count)
                    .height(22.0)
                    .show(ui)
                    .on_hover_text(format!("Split host curve into {count} equal-length pieces"))
                    .clicked()
                    && let Some(new_sid) = sk.data.split_curve_equal_n(host, count, fallback_n)
                {
                    sk.select_split_piece(new_sid, 0, false);
                    *toast_msg = Some((
                        format!("Split curve into {count} equal pieces"),
                        ShredderAccent::Green,
                    ));
                    return;
                }
            }
            if ShredderPillButton::new("Knife")
                .icon(icons::SCISSORS)
                .accent(ShredderAccent::Green)
                .selected(sk.subtool == SketchSubtool::Draw && sk.draw_tool == DrawToolKind::Split)
                .height(22.0)
                .show(ui)
                .on_hover_text("Activate Split Knife to click additional cut points in 3D")
                .clicked()
            {
                sk.draw_tool = DrawToolKind::Split;
                sk.subtool = SketchSubtool::Draw;
            }
        });
    }

    // 2. Cut Marks with exact draggable % slider, 50% Midpoint snap, and individual delete
    if !sp_snap.marks.is_empty() {
        ui.label(
            egui::RichText::new(format!("CUT MARKS ({})", sp_snap.marks.len()))
                .font(text_font(9.5))
                .strong()
                .color(pal.text_subtle),
        );
        let mut mark_to_remove: Option<usize> = None;
        for (mi, mark) in sp_snap.marks.iter().enumerate() {
            let mut pct = (mark.t * 100.0).clamp(0.5, 99.5);
            let prev_pct = pct;
            let field_w = (inner_w - 68.0).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ShredderNumberField::new(&mut pct)
                    .prefix(&format!("Cut {} ", mi + 1))
                    .unit("%")
                    .range(0.5, 99.5)
                    .speed(0.25)
                    .decimals(1)
                    .width(field_w)
                    .height(24.0)
                    .show(ui);
                if ShredderPillButton::new("50%")
                    .accent(ShredderAccent::Blue)
                    .selected((mark.t - 0.5).abs() < 0.005)
                    .height(22.0)
                    .show(ui)
                    .on_hover_text("Snap cut mark to 50% Midpoint")
                    .clicked()
                {
                    pct = 50.0;
                }
                if ShredderPillButton::new("×")
                    .accent(ShredderAccent::Red)
                    .height(22.0)
                    .show(ui)
                    .on_hover_text("Remove this cut mark")
                    .clicked()
                {
                    mark_to_remove = Some(mark.point_idx);
                }
            });
            if (pct - prev_pct).abs() > 1e-3 {
                let _ = sk
                    .data
                    .set_split_mark_t(sid, mark.point_idx, pct / 100.0, fallback_n);
            }
        }
        if let Some(rm_pt) = mark_to_remove {
            let removed = sk.data.remove_split_marks_for_points(&[rm_pt], fallback_n);
            if removed > 0 {
                if !sk.data.splits.iter().any(|s| s.id == sid) {
                    sk.selected_split_pieces.retain(|&(id, _)| id != sid);
                    sk.selection_focus = SketchSelectionFocus::None;
                }
                *toast_msg = Some(("Removed split cut mark".to_owned(), ShredderAccent::Blue));
                return;
            }
        }
    }

    // 3. Pieces list: per-piece arc length, live 3D hover highlight, Solid / Construction toggle
    ui.label(
        egui::RichText::new("PIECES (HOVER TO HIGHLIGHT)")
            .font(text_font(9.5))
            .strong()
            .color(pal.text_subtle),
    );
    let mut hovered_any = false;
    for p_idx in 0..n_pcs {
        let is_hidden = sp_snap.hidden_pieces.contains(&p_idx);
        let is_focused = focused_piece == Some(p_idx);
        let p_len = piece_lens.get(p_idx).copied().unwrap_or(0.0);
        let row_resp = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let sel_lbl = format!("Pc {}  ·  {:.2}", p_idx + 1, p_len);
            let sel_resp = ShredderPillButton::new(&sel_lbl)
                .accent(if is_focused {
                    ShredderAccent::Green
                } else {
                    ShredderAccent::Blue
                })
                .selected(is_focused)
                .height(23.0)
                .show(ui);
            if sel_resp.hovered() {
                hovered_any = true;
                sk.hovered_split_piece = Some((sid, p_idx));
            }
            if sel_resp.clicked() {
                sk.select_split_piece(sid, p_idx, false);
            }

            let mode_lbl = if is_hidden { "Const" } else { "Solid" };
            let mode_resp = ShredderPillButton::new(mode_lbl)
                .accent(if is_hidden {
                    ShredderAccent::Blue
                } else {
                    ShredderAccent::Green
                })
                .selected(!is_hidden)
                .height(23.0)
                .show(ui)
                .on_hover_text("Toggle piece between Solid and Dotted Construction (X)");
            if mode_resp.hovered() {
                hovered_any = true;
                sk.hovered_split_piece = Some((sid, p_idx));
            }
            if mode_resp.clicked()
                && let Some(sp) = sk.data.splits.iter_mut().find(|s| s.id == sid)
            {
                if is_hidden {
                    sp.hidden_pieces.remove(&p_idx);
                } else {
                    sp.hidden_pieces.insert(p_idx);
                }
            }
        });
        if row_resp.response.hovered() {
            hovered_any = true;
            sk.hovered_split_piece = Some((sid, p_idx));
        }
    }
    if !hovered_any && sk.hovered_split_piece.is_some_and(|(s, _)| s == sid) {
        sk.hovered_split_piece = None;
    }

    // 4. Footer actions
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
        if let Some(EdgeTargetRef::Segment(host_gid)) = sp_snap.host
            && ShredderPillButton::new("Edit Host")
                .accent(ShredderAccent::Blue)
                .height(22.0)
                .show(ui)
                .clicked()
        {
            sk.hovered_split_piece = None;
            sk.select_group(host_gid, false);
        }
        if ShredderPillButton::new("Remove Split")
            .icon(icons::TRASH)
            .accent(ShredderAccent::Red)
            .height(22.0)
            .show(ui)
            .clicked()
            && sk.data.ungroup_split(sid)
        {
            sk.hovered_split_piece = None;
            sk.selected_split_pieces.retain(|&(id, _)| id != sid);
            sk.selection_focus = SketchSelectionFocus::None;
            *toast_msg = Some(("Split removed (curve kept)".to_owned(), ShredderAccent::Blue));
        }
    });
}

/// Lightweight collapsible section header strictly reusing SHREDDER's existing typography & caret glyphs.
fn render_collapsible_section_toggle(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    badge: Option<&str>,
    default_open: bool,
) -> bool {
    let pal = active_palette(ui.ctx());
    let key = Id::new(("shredder_collapsible_sec", id_salt));
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(default_open);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let caret = if open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        let resp = ui.add(
            egui::Button::new(
                egui::RichText::new(format!("{caret}  {title}"))
                    .font(text_font(10.5))
                    .strong()
                    .color(pal.text_muted),
            )
            .frame(false),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            open = !open;
            ui.ctx().data_mut(|d| d.insert_temp(key, open));
        }
        if let Some(b) = badge {
            ShredderBadge::new(b).accent(ShredderAccent::Blue).show(ui);
        }
    });
    open
}

fn render_plane_right_card(ctx: &egui::Context, right_rect: Rect, tool: &mut ActiveToolState) {
    if tool.plane_draft.is_none() {
        return;
    }

    let (confirmed, cancelled, collapsed) = render_card_shell(
        ctx,
        "shredder_right_plane_card",
        right_rect,
        "DATUM PLANE",
        |ui, body_rect| {
            let pal = active_palette(ctx);
            let Some(ref mut pl) = tool.plane_draft else {
                return;
            };
            let content_w = body_rect.width();
            let scroll_w = content_w.max(120.0);
            ui.set_min_width(scroll_w);
            ui.set_max_width(scroll_w);
            ui.spacing_mut().item_spacing.y = 7.0;

            ShredderTextField::new(&mut pl.name)
                .placeholder("Plane Name")
                .width(scroll_w)
                .show(ui);

            let mut mode_idx = DatumPlaneAttachMode::ALL
                .iter()
                .position(|&m| m == pl.data.mode)
                .unwrap_or(0);
            let prev_idx = mode_idx;

            ui.allocate_ui_with_layout(
                vec2(content_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let drop_w = (content_w - 34.0 - 8.0).max(96.0);
                    ShredderDropdown::new(
                        "plane_attach_mode_drop",
                        &mut mode_idx,
                        DatumPlaneAttachMode::dropdown_labels(),
                    )
                    .width(drop_w)
                    .height(34.0)
                    .placement(DropdownPlacement::Below)
                    .show(ui);

                    if ShredderButton::new(icons::EYEDROPPER, "Pick")
                        .accent(ShredderAccent::Blue)
                        .selected(pl.eyedropper_active)
                        .active(pl.eyedropper_active)
                        .height(34.0)
                        .expand_mode(ExpandMode::FromCenter)
                        .clamp_right(true)
                        .tooltip("Eyedropper · Click Vertex, Edge, or Surface (up to 3 refs)")
                        .show(ui)
                        .clicked()
                    {
                        pl.eyedropper_active = !pl.eyedropper_active;
                    }
                },
            );

            if mode_idx != prev_idx
                && let Some(&next_mode) = DatumPlaneAttachMode::ALL.get(mode_idx)
            {
                pl.data.mode = next_mode;
            }

            let resolved = pl.data.resolved_mode();
            let badge_txt = if pl.eyedropper_active {
                "Pick Vertex / Edge / Surface...".to_owned()
            } else if pl.data.mode == DatumPlaneAttachMode::Auto {
                format!("Auto -> {}", resolved.label())
            } else {
                format!("Mode: {}", resolved.label())
            };
            ShredderBadge::new(&badge_txt)
                .icon(icons::PARALLELOGRAM)
                .accent(if pl.eyedropper_active {
                    ShredderAccent::Green
                } else {
                    ShredderAccent::Blue
                })
                .show(ui);

            shredder_divider(ui);

            // Section 1: References (open by default)
            let ref_badge = format!("{}/3", pl.data.references.len());
            if render_collapsible_section_toggle(
                ui,
                "plane_refs_sec",
                "REFERENCES",
                Some(&ref_badge),
                true,
            ) {
                if pl.data.references.is_empty() {
                    ui.label(
                        egui::RichText::new("Use Eyedropper to pick 1–3 vertices, edges, or faces")
                            .font(text_font(10.5))
                            .color(pal.text_muted),
                    );
                } else {
                    let mut remove_idx: Option<usize> = None;
                    for (idx, r) in pl.data.references.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ShredderBadge::new(r.kind_badge())
                                .accent(ShredderAccent::Blue)
                                .show(ui);
                            ui.label(
                                egui::RichText::new(r.label())
                                    .font(text_font(11.5))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ShredderPillButton::new("×")
                                    .accent(ShredderAccent::Red)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                    }
                    if let Some(rm) = remove_idx {
                        pl.data.references.remove(rm);
                    }
                    if ShredderPillButton::new("Clear All")
                        .icon(icons::TRASH)
                        .accent(ShredderAccent::Red)
                        .height(22.0)
                        .show(ui)
                        .clicked()
                    {
                        pl.data.references.clear();
                    }
                }
            }

            shredder_divider(ui);

            // Section 2: Offset & Normal (open by default)
            if render_collapsible_section_toggle(
                ui,
                "plane_offset_sec",
                "OFFSET & NORMAL",
                None,
                true,
            ) {
                let half_w = ((scroll_w - 6.0) * 0.5).max(72.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ShredderNumberField::new(&mut pl.data.offset_local[0])
                        .prefix("X ")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(half_w)
                        .height(26.0)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.offset_local[1])
                        .prefix("Y ")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(half_w)
                        .height(26.0)
                        .show(ui);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ShredderNumberField::new(&mut pl.data.offset_local[2])
                        .prefix("Z ")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(half_w)
                        .height(26.0)
                        .show(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ShredderSwitch::new(&mut pl.data.flip_normal)
                            .size(20.0)
                            .show(ui);
                        ui.label(
                            egui::RichText::new("Flip")
                                .font(text_font(11.5))
                                .color(pal.text_muted),
                        );
                    });
                });
            }

            shredder_divider(ui);

            // Section 3: Tilt & Extent (collapsed by default to keep card uncluttered!)
            if render_collapsible_section_toggle(
                ui,
                "plane_tilt_extent_sec",
                "TILT & EXTENT",
                None,
                false,
            ) {
                let third_w = ((scroll_w - 8.0) / 3.0).max(52.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ShredderNumberField::new(&mut pl.data.rotation_deg[0])
                        .prefix("R ")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(third_w)
                        .height(26.0)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.rotation_deg[1])
                        .prefix("P ")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(third_w)
                        .height(26.0)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.rotation_deg[2])
                        .prefix("Y ")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(third_w)
                        .height(26.0)
                        .show(ui);
                });
                let half_w = ((scroll_w - 6.0) * 0.5).max(72.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ShredderNumberField::new(&mut pl.data.size[0])
                        .prefix("W ")
                        .unit("m")
                        .range(0.25, 200.0)
                        .speed(0.1)
                        .decimals(2)
                        .width(half_w)
                        .height(26.0)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.size[1])
                        .prefix("H ")
                        .unit("m")
                        .range(0.25, 200.0)
                        .speed(0.1)
                        .decimals(2)
                        .width(half_w)
                        .height(26.0)
                        .show(ui);
                });
            }
        },
    );

    if collapsed {
        tool.collapse_panel_requested = true;
    }
    if confirmed {
        tool.confirm_plane_requested = true;
    } else if cancelled {
        tool.cancel_plane_requested = true;
    }
}

/// Paints 2D viewport HUD overlays: marquee box select, snap priority pill,
/// 3D constraint dimension/angle labels, and modal G/S/R readout.
pub fn render_viewport_tool_overlays(
    ctx: &egui::Context,
    tool: &ActiveToolState,
    bottom_bar_top_y: Option<f32>,
    cam: Option<(&Camera, &GlobalTransform, bool, f32)>,
) {
    let pal = active_palette(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        Id::new("shredder_viewport_tool_overlays"),
    ));

    if let (Some((camera, cam_gtf, ortho, cam_dist)), Some(sk)) = (cam, tool.sketch_draft.as_ref()) {
        let cam_pos = cam_gtf.translation();
        let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
        let cam_right = cam_gtf.rotation() * Vec3::X;
        let cam_up = cam_gtf.rotation() * Vec3::Y;
        let win_h = ctx.viewport_rect().height().max(120.0);
        if !sk.data.constraints.is_empty() {
            let pts = sk.data.vec3_points();
            let fallback_n = sk.data.support.frame().map(|(_, _, _, n)| n).unwrap_or(-cam_fwd);
            let in_planar_support = sk.data.support.frame().is_some();
            let conflicting_ids = &sk.solver_diagnostics.conflicting_constraint_ids;
            let mut placed_rects: Vec<Rect> = Vec::with_capacity(sk.data.constraints.len());
            for cn in &sk.data.constraints {
                if !sk.show_all_workplane_constraints
                    && !cn.is_visible_in_workplane(sk.active_workplane, in_planar_support)
                {
                    continue;
                }
                if tool
                    .inline_constraint_edit
                    .as_ref()
                    .is_some_and(|e| e.constraint_id == cn.id)
                {
                    continue;
                }
                let mid_approx = sk
                    .data
                    .resolve_anchor_pos(cn.pt_a, &pts)
                    .map(|a| {
                        let b = sk.data.resolve_anchor_pos(cn.pt_b, &pts).unwrap_or(a);
                        (a + b) * 0.5
                    })
                    .unwrap_or(Vec3::ZERO);
                let px_w = world_per_pixel_at(mid_approx, cam_pos, cam_fwd, ortho, cam_dist, win_h);
                let Some((world_p, label)) = constraint_world_label_anchor(
                    cn,
                    &sk.data,
                    &pts,
                    fallback_n,
                    cam_right,
                    cam_up,
                    px_w,
                ) else {
                    continue;
                };
                let Some(mut sp) = project_world_to_screen(camera, cam_gtf, world_p) else {
                    continue;
                };
                let is_sel = sk.selected_constraint_id == Some(cn.id)
                    || sk.selected_constraint_ids.contains(&cn.id);
                let is_conflict = conflicting_ids.contains(&cn.id);
                let is_geom = cn.kind.is_geometric();
                let [wr, wg, wb] = cn.constraint_color_rgb(&sk.data.support);
                let wp_c32 = Color32::from_rgb(
                    (wr * 255.0) as u8,
                    (wg * 255.0) as u8,
                    (wb * 255.0) as u8,
                );
                let conflict_c32 = Color32::from_rgb(239, 68, 68);
                let fill = if is_sel {
                    pal.accent_primary
                } else if is_conflict {
                    conflict_c32
                } else if cn.is_reference {
                    pal.surface.gamma_multiply(0.85)
                } else if is_geom {
                    pal.card_top.gamma_multiply(0.95)
                } else {
                    pal.card_top
                };
                let fg = if is_sel || is_conflict {
                    Color32::WHITE
                } else if is_geom {
                    wp_c32
                } else {
                    pal.text_primary
                };
                let border = if is_sel || is_conflict {
                    Stroke::NONE
                } else {
                    Stroke::new(1.15, wp_c32.gamma_multiply(0.85))
                };
                let font_sz = if is_geom { 10.0 } else { 10.5 };
                let pad = if is_geom { vec2(8.0, 3.0) } else { vec2(10.0, 4.0) };
                let galley = painter.layout_no_wrap(label, text_font(font_sz), fg);
                let badge_sz = galley.size() + pad;
                // Screen-space de-overlapping so multiple constraints on one point (e.g. dual Edge Fix) stay readable
                let mut rect = Rect::from_center_size(sp, badge_sz);
                for _attempt in 0..6 {
                    if !placed_rects.iter().any(|r| r.intersects(rect.expand(1.5))) {
                        break;
                    }
                    sp.x += badge_sz.x * 0.65 + 4.0;
                    rect = Rect::from_center_size(sp, badge_sz);
                }
                placed_rects.push(rect);
                painter.rect(
                    rect,
                    CornerRadius::from(metrics::pill_radius(rect.height())),
                    fill,
                    border,
                    StrokeKind::Inside,
                );
                painter.galley(rect.min + pad * 0.5, galley, fg);
            }
        }
        if sk.subtool == SketchSubtool::Ruler
            && let Some(ptr) = ctx.pointer_hover_pos()
        {
            let origin_hover = sk
                .data
                .support
                .frame()
                .filter(|(po, ..)| po.distance_squared(Vec3::ZERO) > 1e-4)
                .and_then(|(po, ..)| {
                    project_world_to_screen(camera, cam_gtf, po)
                        .filter(|sp| sp.distance(ptr) <= 14.0)
                        .map(|sp| (sp, "Local Origin"))
                })
                .or_else(|| {
                    project_world_to_screen(camera, cam_gtf, Vec3::ZERO)
                        .filter(|sp| sp.distance(ptr) <= 14.0)
                        .map(|sp| (sp, "Origin (0,0,0)"))
                });
            if let Some((sp, o_lbl)) = origin_hover {
                let galley = painter.layout_no_wrap(o_lbl.to_owned(), text_font(11.0), Color32::WHITE);
                let pill_pos = sp + vec2(14.0, -22.0);
                let rect = Rect::from_min_size(pill_pos, galley.size() + vec2(14.0, 6.0));
                painter.rect_filled(
                    rect,
                    CornerRadius::from(metrics::pill_radius(rect.height())),
                    Color32::from_rgb(0xD9, 0x8A, 0x08),
                );
                painter.galley(pill_pos + vec2(7.0, 3.0), galley, Color32::WHITE);
            }
        }
        if sk.picking_constraint_driver.is_some() {
            let vp = ctx.viewport_rect();
            let hud_y = bottom_bar_top_y
                .map(|y| y - 34.0)
                .unwrap_or_else(|| vp.bottom() - 88.0);
            let msg = "Dropper Active · Click target dimension arrow or list item to link (Esc cancels)";
            let galley = painter.layout_no_wrap(msg.to_owned(), text_font(11.5), pal.accent_fg);
            let sz = galley.size() + vec2(22.0, 10.0);
            let rect = Rect::from_center_size(pos2(vp.center().x, hud_y), sz);
            painter.rect_filled(
                rect,
                CornerRadius::from(metrics::pill_radius(sz.y)),
                pal.accent_primary,
            );
            painter.galley(rect.min + vec2(11.0, 5.0), galley, pal.accent_fg);
        }
    }

    if let Some(bs) = tool.box_select
        && bs.is_active_drag()
    {
        let r = bs.rect();
        painter.rect(
            r,
            CornerRadius::from(4.0),
            pal.accent_primary.gamma_multiply(0.14),
            Stroke::new(metrics::BORDER_WIDTH, pal.accent_primary),
            StrokeKind::Inside,
        );
    }

    if let Some(snap) = tool.snap_hover
        && snap.kind != SnapKind::Plane
    {
        let label = if snap.is_origin {
            "Origin (0,0,0)"
        } else {
            match snap.kind {
                SnapKind::Vertex => "Vertex Snap",
                SnapKind::MeshVertex => "Mesh Vertex Snap",
                SnapKind::Midpoint => "Midpoint Snap",
                SnapKind::Intersect => "Intersect Snap",
                SnapKind::Grid => "Grid Snap",
                SnapKind::Edge => "Edge Snap",
                SnapKind::Surface => "Surface Snap",
                SnapKind::Axis(AxisDir::X) => "X Axis Snap",
                SnapKind::Axis(AxisDir::Y) => "Y Axis Snap",
                SnapKind::Axis(AxisDir::Z) => "Z Axis Snap",
                SnapKind::Plane => "",
            }
        };
        let pill_pos = snap.screen_pos + vec2(14.0, -24.0);
        let galley = painter.layout_no_wrap(label.to_owned(), text_font(11.0), Color32::WHITE);
        let pill_rect = Rect::from_min_size(pill_pos, galley.size() + vec2(16.0, 8.0));
        let col = if snap.is_origin {
            Color32::from_rgb(0xD9, 0x8A, 0x08)
        } else {
            match snap.kind {
                SnapKind::Vertex => pal.accent_secondary,
                SnapKind::MeshVertex => Color32::from_rgb(0xD9, 0x86, 0x1A),
                SnapKind::Midpoint => Color32::from_rgb(0x14, 0x9C, 0xBA),
                SnapKind::Intersect => Color32::from_rgb(0xD8, 0x2B, 0xD8),
                SnapKind::Grid => Color32::from_rgb(0x16, 0x9C, 0x62),
                SnapKind::Edge | SnapKind::Surface => pal.accent_primary,
                SnapKind::Axis(AxisDir::X) => Color32::from_rgb(0xD6, 0x33, 0x38),
                SnapKind::Axis(AxisDir::Y) => Color32::from_rgb(0x1F, 0xAD, 0x57),
                SnapKind::Axis(AxisDir::Z) => Color32::from_rgb(0x24, 0x7A, 0xE6),
                SnapKind::Plane => pal.surface,
            }
        };
        painter.rect_filled(pill_rect, CornerRadius::from(metrics::pill_radius(22.0)), col);
        painter.galley(pill_pos + vec2(8.0, 4.0), galley, Color32::WHITE);
    }

    // Live 3D Sketch Cursor HUD: active plane / axis lock, live length & angle / arc radius,
    // direct numeric typing badge, and interactive Fillet / Chamfer corner readout.
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref sk) = tool.sketch_draft
        && sk.subtool == SketchSubtool::Draw
    {
        let vp = ctx.viewport_rect();
        let axis_badge_col = |ax: AxisDir| -> Color32 {
            match ax {
                AxisDir::X => Color32::from_rgb(0xD6, 0x33, 0x38),
                AxisDir::Y => Color32::from_rgb(0x1F, 0xAD, 0x57),
                AxisDir::Z => Color32::from_rgb(0x24, 0x7A, 0xE6),
            }
        };
        let plane_badge_col = |pl: Free3dPlane| -> Color32 {
            match pl {
                Free3dPlane::XY => Color32::from_rgb(0x24, 0x7A, 0xE6),
                Free3dPlane::YZ => Color32::from_rgb(0xD6, 0x33, 0x38),
                Free3dPlane::XZ => Color32::from_rgb(0x1F, 0xAD, 0x57),
            }
        };

        if sk.draw_tool == DrawToolKind::Split {
            if let Some(cut) = sk.hovered_split_cut {
                let tag = if cut.snapped_mid {
                    format!("Split 50% (Mid)  ·  {:.2} / {:.2}", cut.arc_pos, cut.total_len)
                } else {
                    format!(
                        "Split {:.1}%  ·  {:.2} / {:.2}",
                        cut.t * 100.0,
                        cut.arc_pos,
                        cut.total_len
                    )
                };
                let text = if !sk.draw_numeric_buf.is_empty() {
                    format!("{tag}  ·  {}% ⏎", sk.draw_numeric_buf)
                } else {
                    tag
                };
                let galley = painter.layout_no_wrap(text, text_font(11.0), Color32::WHITE);
                let sz = galley.size() + vec2(16.0, 8.0);
                let pos = pos2(
                    (cut.screen_pos.x + 14.0)
                        .clamp(vp.left() + 8.0, (vp.right() - sz.x - 8.0).max(vp.left() + 8.0)),
                    (cut.screen_pos.y - sz.y - 12.0)
                        .clamp(vp.top() + 8.0, (vp.bottom() - sz.y - 8.0).max(vp.top() + 8.0)),
                );
                let r = Rect::from_min_size(pos, sz);
                let bg = if cut.snapped_mid {
                    Color32::from_rgb(28, 178, 134)
                } else {
                    Color32::from_rgb(208, 62, 162)
                };
                painter.rect_filled(r, CornerRadius::from(metrics::pill_radius(sz.y)), bg);
                painter.galley(pos + vec2(8.0, 4.0), galley, Color32::WHITE);
            }
        } else if matches!(sk.draw_tool, DrawToolKind::Fillet | DrawToolKind::Chamfer) {
            if let Some(ref cp) = sk.hovered_corner
                && let Some((camera, cam_gtf, _, _)) = cam
                && let Some(sp) = project_world_to_screen(camera, cam_gtf, cp.corner_pos)
            {
                let mut text = if cp.is_fillet {
                    format!("Fillet  R {:.3}", cp.effective_value)
                } else {
                    format!("Chamfer  D {:.3}", cp.effective_value)
                };
                if !sk.draw_numeric_buf.is_empty() {
                    text.push_str(&format!("  ·  {} ⏎", sk.draw_numeric_buf));
                }
                let galley = painter.layout_no_wrap(text, text_font(11.0), Color32::WHITE);
                let sz = galley.size() + vec2(16.0, 8.0);
                let pos = pos2(
                    (sp.x + 14.0).clamp(vp.left() + 8.0, (vp.right() - sz.x - 8.0).max(vp.left() + 8.0)),
                    (sp.y + 14.0).clamp(vp.top() + 8.0, (vp.bottom() - sz.y - 8.0).max(vp.top() + 8.0)),
                );
                let r = Rect::from_min_size(pos, sz);
                painter.rect_filled(
                    r,
                    CornerRadius::from(metrics::pill_radius(sz.y)),
                    Color32::from_rgb(0x16, 0x9C, 0x62),
                );
                painter.galley(pos + vec2(8.0, 4.0), galley, Color32::WHITE);
            } else if !sk.draw_numeric_buf.is_empty()
                && let Some(ptr) = ctx.pointer_hover_pos()
            {
                let prefix = if sk.draw_tool == DrawToolKind::Fillet {
                    "Fillet R"
                } else {
                    "Chamfer D"
                };
                let text = format!("{prefix} = {} ⏎", sk.draw_numeric_buf);
                let galley = painter.layout_no_wrap(text, text_font(11.0), pal.accent_fg);
                let sz = galley.size() + vec2(16.0, 8.0);
                let pos = pos2(
                    (ptr.x + 16.0).clamp(vp.left() + 8.0, (vp.right() - sz.x - 8.0).max(vp.left() + 8.0)),
                    (ptr.y + 18.0).clamp(vp.top() + 8.0, (vp.bottom() - sz.y - 8.0).max(vp.top() + 8.0)),
                );
                let r = Rect::from_min_size(pos, sz);
                painter.rect_filled(r, CornerRadius::from(metrics::pill_radius(sz.y)), pal.accent_primary);
                painter.galley(pos + vec2(8.0, 4.0), galley, pal.accent_fg);
            }
        } else if let Some(snap) = tool.snap_hover {
            let mut badge_tag: Option<(String, Color32)> = None;
            if let Some(hint) = sk.live_auto_constraint {
                let col = match hint {
                    crate::cad_tools::AutoConstraintHint::Horizontal => Color32::from_rgb(232, 72, 72),
                    crate::cad_tools::AutoConstraintHint::Vertical => Color32::from_rgb(56, 196, 102),
                    crate::cad_tools::AutoConstraintHint::Perpendicular => Color32::from_rgb(228, 86, 198),
                    crate::cad_tools::AutoConstraintHint::CoincidentOrigin
                    | crate::cad_tools::AutoConstraintHint::CoincidentPoint => Color32::from_rgb(245, 194, 42),
                    crate::cad_tools::AutoConstraintHint::PointOnEdge => Color32::from_rgb(38, 214, 240),
                    crate::cad_tools::AutoConstraintHint::Intersection => Color32::from_rgb(230, 82, 224),
                    crate::cad_tools::AutoConstraintHint::Midpoint => Color32::from_rgb(92, 178, 250),
                };
                badge_tag = Some((format!("{} {}", hint.glyph(), hint.label()), col));
            } else if snap.kind == SnapKind::Intersect {
                badge_tag = Some(("× Intersect".to_owned(), Color32::from_rgb(230, 82, 224)));
            } else if let Some(ax) = sk.draw_axis_lock {
                let lbl = if sk.data.support.frame().is_some() {
                    match ax {
                        AxisDir::X => "Lock U",
                        AxisDir::Y => "Lock V",
                        AxisDir::Z => "Lock N",
                    }
                } else {
                    match ax {
                        AxisDir::X => "Lock X",
                        AxisDir::Y => "Lock Y",
                        AxisDir::Z => "Lock Z",
                    }
                };
                badge_tag = Some((lbl.to_owned(), axis_badge_col(ax)));
            } else if let Some(ax) = sk.draw_ortho_inferred {
                badge_tag = Some((format!("Ortho {}", ax.label()), axis_badge_col(ax).gamma_multiply(0.88)));
            } else if sk.data.support.frame().is_none() {
                badge_tag = Some((
                    sk.free_3d_plane.label().to_owned(),
                    plane_badge_col(sk.free_3d_plane),
                ));
            }

            let mut metrics_str = String::new();
            if let Some(DrawShapeStage::CircleRadius1 { center, .. }) = sk.draw_shape_stage {
                let delta = snap.world_pos - center;
                let r1 = delta.length();
                if r1 > 1e-4 {
                    let (_, u, v, _) = sk.effective_draw_plane();
                    let du = delta.dot(u);
                    let dv = delta.dot(v);
                    let ang = if du * du + dv * dv > 1e-8 {
                        dv.atan2(du).to_degrees()
                    } else {
                        0.0
                    };
                    metrics_str = format!("R1 {:.2}  ·  ∠ {:.1}°", r1, ang);
                }
            } else if let Some(DrawShapeStage::CircleRadius2 { center, p1, .. }) =
                sk.draw_shape_stage
            {
                let r1 = p1.distance(center);
                let (p2, is_circle) = sk.live_circle_p2_preview.unwrap_or((snap.world_pos, false));
                let r2 = p2.distance(center);
                if is_circle {
                    badge_tag = Some(("Circle 90°".to_owned(), Color32::from_rgb(34, 197, 94)));
                    metrics_str = format!("R {:.2}  (R1=R2)", r1);
                } else {
                    badge_tag = Some(("Ellipse 90°".to_owned(), Color32::from_rgb(245, 158, 11)));
                    metrics_str = format!("R1 {:.2}  ·  R2 {:.2}", r1, r2);
                }
            } else if sk.draw_tool == DrawToolKind::TangentArc
                && let Some((start, tan)) = match sk.draw_shape_stage {
                    Some(DrawShapeStage::TangentArcEnd { start, tangent, .. }) => Some((start, tangent)),
                    None => sk.active_draw_tangent().map(|(_, s, t)| (s, t)),
                    _ => None,
                }
            {
                let chord = snap.world_pos.distance(start);
                if let Some((_, rad)) =
                    SketchData::compute_tangent_arc_midpoint(start, tan, snap.world_pos)
                    && rad.is_finite()
                {
                    metrics_str = format!("R {:.2}  ·  L {:.2}", rad, chord);
                } else if chord > 1e-4 {
                    metrics_str = format!("L {:.2}", chord);
                }
            } else if let Some(anchor) = sk.active_draw_anchor() {
                let delta = snap.world_pos - anchor;
                let dist = delta.length();
                if dist > 1e-4 {
                    let (_, u, v, _) = sk.effective_draw_plane();
                    let du = delta.dot(u);
                    let dv = delta.dot(v);
                    let ang = if du * du + dv * dv > 1e-8 {
                        dv.atan2(du).to_degrees()
                    } else {
                        0.0
                    };
                    metrics_str = format!("L {:.2}  ·  ∠ {:.1}°", dist, ang);
                }
            } else if let Some((po, pu, pv, _)) = sk.data.support.frame() {
                let rel = snap.world_pos - po;
                metrics_str = format!("U {:.2}  ·  V {:.2}", rel.dot(pu), rel.dot(pv));
            }

            let typed_str = if !sk.draw_numeric_buf.is_empty() {
                Some(format!("{} ⏎", sk.draw_numeric_buf))
            } else {
                None
            };

            if badge_tag.is_some() || !metrics_str.is_empty() || typed_str.is_some() {
                let mut total_w = 8.0_f32;
                let pill_h = 24.0_f32;
                let tag_galley = badge_tag.as_ref().map(|(lbl, col)| {
                    let g = painter.layout_no_wrap(lbl.clone(), text_font(10.0), Color32::WHITE);
                    total_w += g.size().x + 12.0;
                    (g, *col)
                });
                let metrics_galley = (!metrics_str.is_empty()).then(|| {
                    let g = painter.layout_no_wrap(metrics_str, text_font(11.0), pal.text_primary);
                    if tag_galley.is_some() {
                        total_w += 6.0;
                    }
                    total_w += g.size().x + 4.0;
                    g
                });
                let typed_galley = typed_str.map(|ts| {
                    let g = painter.layout_no_wrap(ts, text_font(11.0), pal.accent_fg);
                    if tag_galley.is_some() || metrics_galley.is_some() {
                        total_w += 6.0;
                    }
                    total_w += g.size().x + 12.0;
                    g
                });
                total_w += 4.0;

                let hud_pos = pos2(
                    (snap.screen_pos.x + 16.0).clamp(
                        vp.left() + 8.0,
                        (vp.right() - total_w - 8.0).max(vp.left() + 8.0),
                    ),
                    (snap.screen_pos.y + 18.0).clamp(
                        vp.top() + 8.0,
                        (vp.bottom() - pill_h - 8.0).max(vp.top() + 8.0),
                    ),
                );
                let hud_rect = Rect::from_min_size(hud_pos, vec2(total_w, pill_h));
                painter.rect(
                    hud_rect,
                    CornerRadius::from(metrics::pill_radius(pill_h)),
                    pal.surface.gamma_multiply(0.95),
                    Stroke::new(1.0, pal.divider),
                    StrokeKind::Inside,
                );

                let mut cx = hud_rect.left() + 4.0;
                if let Some((g, col)) = tag_galley {
                    let bw = g.size().x + 10.0;
                    let bh = 17.0_f32;
                    let br = Rect::from_min_size(
                        pos2(cx, hud_rect.center().y - bh * 0.5),
                        vec2(bw, bh),
                    );
                    painter.rect_filled(br, CornerRadius::from(metrics::pill_radius(bh)), col);
                    painter.galley(
                        pos2(br.left() + 5.0, br.center().y - g.size().y * 0.5),
                        g,
                        Color32::WHITE,
                    );
                    cx += bw + 6.0;
                }
                if let Some(g) = metrics_galley {
                    let gw = g.size().x;
                    painter.galley(
                        pos2(cx, hud_rect.center().y - g.size().y * 0.5),
                        g,
                        pal.text_primary,
                    );
                    cx += gw + 6.0;
                }
                if let Some(g) = typed_galley {
                    let bw = g.size().x + 10.0;
                    let bh = 17.0_f32;
                    let br = Rect::from_min_size(
                        pos2(cx, hud_rect.center().y - bh * 0.5),
                        vec2(bw, bh),
                    );
                    painter.rect_filled(
                        br,
                        CornerRadius::from(metrics::pill_radius(bh)),
                        pal.accent_primary,
                    );
                    painter.galley(
                        pos2(br.left() + 5.0, br.center().y - g.size().y * 0.5),
                        g,
                        pal.accent_fg,
                    );
                }
            }
        }
    }

    if let Some(ref m) = tool.modal {
        let vp = ctx.viewport_rect();
        let hud_y = bottom_bar_top_y
            .map(|y| y - 34.0)
            .unwrap_or_else(|| vp.bottom() - 88.0);
        let msg = format!(
            "{}  ·  {}  ·  X / Y / Z Axis · LMB Confirm · RMB Cancel",
            m.readout,
            m.axis.label()
        );
        let galley = painter.layout_no_wrap(msg, text_font(12.0), pal.text_primary);
        let sz = galley.size() + vec2(26.0, 12.0);
        let rect = Rect::from_center_size(pos2(vp.center().x, hud_y), sz);
        painter.rect_filled(
            rect,
            CornerRadius::from(metrics::pill_radius(sz.y)),
            pal.surface,
        );
        painter.galley(rect.min + vec2(13.0, 6.0), galley, pal.text_primary);
    }
}

/// Evaluates a simple CAD arithmetic expression (`+`, `-`, `*`, `/`, parentheses, unary `-`).
/// Supports direct numbers (`12.5`) as well as expressions (`25 / 2`, `(10 + 4) * 1.5`, `90 - 15`).
pub fn eval_cad_expr(raw: &str) -> Option<f32> {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.skip_ws();
            self.bytes.get(self.pos).copied()
        }
        fn parse_expr(&mut self) -> Option<f32> {
            let mut val = self.parse_term()?;
            loop {
                match self.peek() {
                    Some(b'+') => {
                        self.pos += 1;
                        val += self.parse_term()?;
                    }
                    Some(b'-') => {
                        self.pos += 1;
                        val -= self.parse_term()?;
                    }
                    _ => break,
                }
            }
            Some(val)
        }
        fn parse_term(&mut self) -> Option<f32> {
            let mut val = self.parse_unary()?;
            loop {
                match self.peek() {
                    Some(b'*') => {
                        self.pos += 1;
                        val *= self.parse_unary()?;
                    }
                    Some(b'/') => {
                        self.pos += 1;
                        let rhs = self.parse_unary()?;
                        if rhs.abs() <= 1e-9 {
                            return None;
                        }
                        val /= rhs;
                    }
                    _ => break,
                }
            }
            Some(val)
        }
        fn parse_unary(&mut self) -> Option<f32> {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    self.parse_unary()
                }
                Some(b'-') => {
                    self.pos += 1;
                    Some(-self.parse_unary()?)
                }
                _ => self.parse_primary(),
            }
        }
        fn parse_primary(&mut self) -> Option<f32> {
            if self.peek() == Some(b'(') {
                self.pos += 1;
                let v = self.parse_expr()?;
                if self.peek() != Some(b')') {
                    return None;
                }
                self.pos += 1;
                return Some(v);
            }
            self.skip_ws();
            let start = self.pos;
            let mut has_dot = false;
            let mut has_digit = false;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_digit() {
                    has_digit = true;
                    self.pos += 1;
                } else if b == b'.' && !has_dot {
                    has_dot = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if !has_digit {
                return None;
            }
            let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
            slice.parse::<f32>().ok().filter(|v| v.is_finite())
        }
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut p = Parser {
        bytes: trimmed.as_bytes(),
        pos: 0,
    };
    let val = p.parse_expr()?;
    p.skip_ws();
    (p.pos == p.bytes.len() && val.is_finite()).then_some(val)
}

/// Applies a parsed inline constraint edit value (supports numbers and `+ - * / ()` expressions)
/// to `constraint_id` / `channel`, clears any linked Dropper reference on that channel when an
/// explicit numeric override is submitted, solves constraints, and queues undo.
pub fn apply_inline_constraint_edit_value(
    tool: &mut ActiveToolState,
    constraint_id: u64,
    channel: ConstraintChannel,
    raw_value: &str,
) -> Result<(), &'static str> {
    let Some(val) = eval_cad_expr(raw_value) else {
        return Err("Invalid constraint value or expression");
    };
    if !val.is_finite() {
        return Err("Constraint value must be finite");
    }
    let Some(ref mut sk) = tool.sketch_draft else {
        return Err("No active sketch draft");
    };
    let prev_data = sk.data.clone();
    let Some(cn) = sk
        .data
        .constraints
        .iter_mut()
        .find(|c| c.id == constraint_id)
    else {
        return Err("Constraint no longer exists");
    };
    match channel {
        ConstraintChannel::Direct => {
            cn.direct = true;
            cn.target_direct = val.max(0.0);
        }
        ConstraintChannel::X => {
            cn.enable_x = true;
            cn.target_x = val;
        }
        ConstraintChannel::Y => {
            cn.enable_y = true;
            cn.target_y = val;
        }
        ConstraintChannel::Z => {
            cn.enable_z = true;
            cn.target_z = val;
        }
        ConstraintChannel::Angle => {
            cn.target_angle_deg = normalize_angle_360(val);
        }
    }
    cn.set_ref_for_channel(channel, None);
    sk.data.solve_constraints(&[]);
    if sk.data != prev_data {
        tool.pending_ui_undo_diff.push((Some(prev_data), None));
    }
    Ok(())
}

/// Renders the upgraded floating inline viewport editor when the user double-clicks a dimension/angle
/// arrow or badge in the viewport:
/// - Respects & displays active Dropper driver links (`= D#`) without blindly wiping them,
/// - Provides 1-click Dropper Link (`icons::EYEDROPPER`), Unlink (`icons::LINK_BREAK`), and Reference (`Ref`) toggle,
/// - Supports live arithmetic expressions (`12.5 * 2`, `24 / 2`, `(10 + 4) / 2`).
pub fn render_inline_constraint_editor(
    ctx: &egui::Context,
    tool: &mut ActiveToolState,
    cam: Option<(&Camera, &GlobalTransform, bool, f32)>,
) -> Option<Rect> {
    let (cid, ch, cached_pos, was_just_opened) = {
        let ed = tool.inline_constraint_edit.as_ref()?;
        (ed.constraint_id, ed.channel, ed.screen_pos, ed.select_all_on_focus)
    };

    let (live_pos, title_tag, linked_driver_info, is_ref_dim, current_numeric_val) = {
        let Some(ref sk) = tool.sketch_draft else {
            tool.inline_constraint_edit = None;
            return None;
        };
        let Some(cn) = sk.data.constraints.iter().find(|c| c.id == cid) else {
            tool.inline_constraint_edit = None;
            return None;
        };
        let kind_pfx = match cn.kind {
            SketchConstraintKind::Angle => "∠",
            SketchConstraintKind::Distance => "D",
            other => other.glyph(),
        };
        let ch_lbl = match ch {
            ConstraintChannel::Direct => "Dist",
            ConstraintChannel::X => "X / U",
            ConstraintChannel::Y => "Y / V",
            ConstraintChannel::Z => "Z",
            ConstraintChannel::Angle => "Angle",
        };
        let tag = format!("{kind_pfx}{cid} · {ch_lbl}");
        let linked = cn.ref_for_channel(ch).map(|vref| {
            let src_val = sk
                .data
                .constraints
                .iter()
                .find(|c| c.id == vref.source_id)
                .map(|sc| match vref.source_channel {
                    ConstraintChannel::Direct => sc.target_direct,
                    ConstraintChannel::X => sc.target_x,
                    ConstraintChannel::Y => sc.target_y,
                    ConstraintChannel::Z => sc.target_z,
                    ConstraintChannel::Angle => sc.target_angle_deg,
                });
            let src_ch = match vref.source_channel {
                ConstraintChannel::Direct => "",
                ConstraintChannel::X => ".X",
                ConstraintChannel::Y => ".Y",
                ConstraintChannel::Z => ".Z",
                ConstraintChannel::Angle => "°",
            };
            let src_tag = format!("D{}{}", vref.source_id, src_ch);
            (src_tag, src_val)
        });
        let cur_val = match ch {
            ConstraintChannel::Direct => cn.target_direct,
            ConstraintChannel::X => cn.target_x,
            ConstraintChannel::Y => cn.target_y,
            ConstraintChannel::Z => cn.target_z,
            ConstraintChannel::Angle => cn.target_angle_deg,
        };
        let lp = if let Some((camera, cam_gtf, ortho, cam_dist)) = cam {
            let pts = sk.data.vec3_points();
            let fallback_n = sk.data.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
            let cam_pos = cam_gtf.translation();
            let cam_fwd = *cam_gtf.forward();
            let cam_right = cam_gtf.rotation() * Vec3::X;
            let cam_up = cam_gtf.rotation() * Vec3::Y;
            let win_h = ctx.viewport_rect().height().max(1.0);
            let mid = sk
                .data
                .resolve_anchor_pos(cn.pt_a, &pts)
                .zip(sk.data.resolve_anchor_pos(cn.pt_b, &pts))
                .map(|(a, b)| (a + b) * 0.5)
                .unwrap_or(Vec3::ZERO);
            let px_w = world_per_pixel_at(mid, cam_pos, cam_fwd, ortho, cam_dist, win_h);
            constraint_world_label_anchor(
                cn,
                &sk.data,
                &pts,
                fallback_n,
                cam_right,
                cam_up,
                px_w,
            )
            .and_then(|(wp, _)| project_world_to_screen(camera, cam_gtf, wp))
            .unwrap_or(cached_pos)
        } else {
            cached_pos
        };
        (lp, tag, linked, cn.is_reference, cur_val)
    };

    if let Some(ref mut ed) = tool.inline_constraint_edit {
        ed.screen_pos = live_pos;
    }

    let unit = match ch {
        ConstraintChannel::Angle => "°",
        ConstraintChannel::Direct
        | ConstraintChannel::X
        | ConstraintChannel::Y
        | ConstraintChannel::Z => "mm",
    };

    let is_linked = linked_driver_info.is_some();
    let vp = ctx.viewport_rect();
    let safe_vp = Rect::from_min_max(
        pos2(vp.left() + 12.0, (vp.top() + 56.0).min(vp.bottom() - 60.0)),
        pos2(
            (vp.right() - 12.0).max(vp.left() + 264.0),
            (vp.bottom() - 56.0).max(vp.top() + 160.0),
        ),
    );
    let card_w = 268.0_f32;
    let inner_w = card_w - 24.0; // 244px exact inner layout width (Margin::symmetric(12, 10))
    let est_h = if is_linked { 174.0_f32 } else { 144.0_f32 };
    // Anchor cleanly below the 3D dimension badge so it never covers the dimension itself;
    // flip cleanly above if near the bottom edge of the viewport.
    let anchor_gap = 22.0_f32;
    let preferred_top = if live_pos.y + anchor_gap + est_h <= safe_vp.bottom() {
        live_pos.y + anchor_gap
    } else {
        live_pos.y - anchor_gap - est_h
    };
    let top_left = pos2(
        (live_pos.x - card_w * 0.5)
            .clamp(safe_vp.left(), (safe_vp.right() - card_w).max(safe_vp.left())),
        preferred_top.clamp(safe_vp.top(), (safe_vp.bottom() - est_h).max(safe_vp.top())),
    );

    let pal = active_palette(ctx);
    let mut submit = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut start_dropper_pick = false;
    let mut unlink_driver_req = false;
    let mut toggle_ref_req = false;

    let area_resp = egui::Area::new(Id::new("inline_constraint_editor_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(top_left)
        .constrain_to(safe_vp)
        .show(ctx, |ui| {
            ShredderCard::new("inline_constraint_editor_card")
                .min_width(card_w)
                .max_width(card_w)
                .padding(Margin::symmetric(12, 10))
                .corner_radius(CornerRadius::same(14))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

                    // ---- BAND 1: Compact Borderless Header Row ----
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, 20.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let title_w = inner_w - 26.0;
                            ui.allocate_ui_with_layout(
                                vec2(title_w, 20.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(&title_tag)
                                            .font(text_font(12.0))
                                            .strong()
                                            .color(pal.text_primary),
                                    );
                                    if is_ref_dim {
                                        ui.label(
                                            egui::RichText::new("REF")
                                                .font(text_font(9.5))
                                                .strong()
                                                .color(pal.accent_green),
                                        );
                                    }
                                },
                            );
                            let (x_rect, x_resp) =
                                ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                            if x_resp.hovered() {
                                ctx.set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    x_rect,
                                    CornerRadius::same(10),
                                    pal.surface_hover,
                                );
                            }
                            let x_fg = if x_resp.hovered() {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            };
                            let xg = ui.painter().layout_no_wrap(
                                icons::X.to_owned(),
                                icon_font(12.0),
                                x_fg,
                            );
                            ui.painter().galley(x_rect.center() - xg.size() * 0.5, xg, x_fg);
                            if x_resp.on_hover_text("Close (Esc)").clicked() {
                                cancel = true;
                            }
                        },
                    );

                    // ---- BAND 2: Full-Width Numeric Input (zero chance of overlapping buttons) ----
                    let mut expr_preview: Option<f32> = None;
                    if let Some(ref mut ed) = tool.inline_constraint_edit {
                        let has_op = ed
                            .buffer
                            .chars()
                            .skip(1)
                            .any(|c| matches!(c, '+' | '-' | '*' | '/'));
                        if has_op {
                            expr_preview = eval_cad_expr(&ed.buffer);
                        }
                        let resp = ShredderTextField::new(&mut ed.buffer)
                            .unit(unit)
                            .width(inner_w)
                            .height(34.0)
                            .force_active_style(true)
                            .show(ui);
                        if ed.select_all_on_focus {
                            resp.request_focus();
                            if resp.has_focus() {
                                if let Some(mut state) =
                                    egui::TextEdit::load_state(ctx, resp.id)
                                {
                                    let len = ed.buffer.chars().count();
                                    state.cursor.set_char_range(Some(
                                        egui::text::CCursorRange::two(
                                            egui::text::CCursor::new(0),
                                            egui::text::CCursor::new(len),
                                        ),
                                    ));
                                    state.store(ctx, resp.id);
                                }
                                ed.select_all_on_focus = false;
                            }
                        }
                        if resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                    }

                    // Optional live math expression preview
                    if let Some(ev) = expr_preview {
                        ui.label(
                            egui::RichText::new(format!("= {:.3} {}", ev, unit))
                                .font(text_font(10.5))
                                .strong()
                                .color(pal.accent_green),
                        );
                    }

                    // ---- Optional Borderless Active Dropper Driver Banner ----
                    if let Some((ref src_tag, src_val_opt)) = linked_driver_info {
                        let drv_txt = if let Some(sv) = src_val_opt {
                            format!("Driven by {src_tag} ({sv:.2}{unit})")
                        } else {
                            format!("Driven by {src_tag}")
                        };
                        let (row_rect, _) =
                            ui.allocate_exact_size(vec2(inner_w, 24.0), Sense::hover());
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(12),
                            pal.accent_green.gamma_multiply(0.16),
                        );
                        let link_g = ui.painter().layout_no_wrap(
                            icons::LINK.to_owned(),
                            icon_font(11.5),
                            pal.accent_green,
                        );
                        ui.painter().galley(
                            pos2(row_rect.left() + 8.0, row_rect.center().y - link_g.size().y * 0.5),
                            link_g,
                            pal.accent_green,
                        );
                        let txt_g = ui.painter().layout_no_wrap(
                            drv_txt,
                            text_font(10.5),
                            pal.text_primary,
                        );
                        let txt_clip = Rect::from_min_max(
                            pos2(row_rect.left() + 24.0, row_rect.top()),
                            pos2(row_rect.right() - 26.0, row_rect.bottom()),
                        );
                        ui.painter().with_clip_rect(txt_clip).galley(
                            pos2(txt_clip.left(), row_rect.center().y - txt_g.size().y * 0.5),
                            txt_g,
                            pal.text_primary,
                        );
                        let unlink_rect = Rect::from_min_size(
                            pos2(row_rect.right() - 22.0, row_rect.top() + 2.0),
                            vec2(20.0, 20.0),
                        );
                        let unlink_resp = ui.interact(
                            unlink_rect,
                            Id::new(("inline_ed_unlink", cid)),
                            Sense::click(),
                        );
                        if unlink_resp.hovered() {
                            ctx.set_cursor_icon(CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                unlink_rect,
                                CornerRadius::same(10),
                                pal.accent_red.gamma_multiply(0.24),
                            );
                        }
                        let ul_fg = if unlink_resp.hovered() {
                            pal.accent_red
                        } else {
                            pal.text_muted
                        };
                        let ul_g = ui.painter().layout_no_wrap(
                            icons::LINK_BREAK.to_owned(),
                            icon_font(12.0),
                            ul_fg,
                        );
                        ui.painter().galley(
                            unlink_rect.center() - ul_g.size() * 0.5,
                            ul_g,
                            ul_fg,
                        );
                        if unlink_resp
                            .on_hover_text("Unlink Dropper driver reference")
                            .clicked()
                        {
                            unlink_driver_req = true;
                        }
                    }

                    // ---- BAND 3: Native Shredder Pill Primary Actions (Apply + Cancel) ----
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ShredderPillButton::new("Apply")
                            .icon(icons::CHECK)
                            .accent(ShredderAccent::Green)
                            .selected(true)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Apply value or expression (Enter)")
                            .clicked()
                        {
                            submit = true;
                        }
                        if ShredderPillButton::new("Cancel")
                            .icon(icons::X)
                            .accent(ShredderAccent::Red)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Cancel edit (Esc)")
                            .clicked()
                        {
                            cancel = true;
                        }
                    });

                    // ---- BAND 4: Native Shredder Pill Constraint Options ----
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ShredderPillButton::new(if is_linked {
                            "Relink Driver"
                        } else {
                            "Pick Driver"
                        })
                        .icon(icons::EYEDROPPER)
                        .accent(ShredderAccent::Green)
                        .selected(is_linked)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text(
                            "Dropper · Click another dimension/angle in 3D to drive this value",
                        )
                        .clicked()
                        {
                            start_dropper_pick = true;
                        }
                        if ShredderPillButton::new(if is_ref_dim {
                            "Reference"
                        } else {
                            "Driving"
                        })
                        .accent(ShredderAccent::Blue)
                        .selected(is_ref_dim)
                        .height(26.0)
                        .show(ui)
                        .on_hover_text("Toggle Driving constraint vs Read-Only Reference dimension")
                        .clicked()
                        {
                            toggle_ref_req = true;
                        }
                    });
                });
        });

    let popup_rect = area_resp.response.rect;
    if !was_just_opened
        && !start_dropper_pick
        && !unlink_driver_req
        && !toggle_ref_req
        && ctx.input(|i| i.pointer.primary_pressed())
        && ctx
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| !popup_rect.contains(p))
    {
        cancel = true;
    }

    if start_dropper_pick {
        if let Some(ref mut sk) = tool.sketch_draft {
            sk.picking_constraint_driver = Some((cid, ch));
            sk.subtool = SketchSubtool::Ruler;
        }
        tool.inline_constraint_edit = None;
        tool.push_toast(
            "Dropper active · Click another dimension or angle in 3D to link",
            ShredderAccent::Green,
        );
    } else if unlink_driver_req {
        let mut unlinked = false;
        if let Some(ref mut sk) = tool.sketch_draft {
            let prev = sk.data.clone();
            if let Some(cn) = sk.data.constraints.iter_mut().find(|c| c.id == cid) {
                cn.set_ref_for_channel(ch, None);
                unlinked = true;
            }
            if unlinked && sk.data != prev {
                tool.pending_ui_undo_diff.push((Some(prev), None));
            }
        }
        if unlinked {
            tool.push_toast("Unlinked Dropper driver", ShredderAccent::Blue);
        }
    } else if toggle_ref_req {
        let mut toggled_to: Option<bool> = None;
        if let Some(ref mut sk) = tool.sketch_draft {
            let prev = sk.data.clone();
            if let Some(cn) = sk.data.constraints.iter_mut().find(|c| c.id == cid) {
                cn.is_reference = !cn.is_reference;
                toggled_to = Some(cn.is_reference);
            }
            if toggled_to.is_some() {
                sk.data.solve_constraints(&[]);
                if sk.data != prev {
                    tool.pending_ui_undo_diff.push((Some(prev), None));
                }
            }
        }
        if let Some(now_ref) = toggled_to {
            tool.push_toast(
                if now_ref {
                    "Switched to Reference dimension"
                } else {
                    "Switched to Driving constraint"
                },
                ShredderAccent::Blue,
            );
        }
    } else if cancel {
        tool.inline_constraint_edit = None;
    } else if submit {
        if let Some(ed) = tool.inline_constraint_edit.take() {
            // Respect active Dropper link if user hits Enter without changing the numeric value!
            let unchanged_while_linked = is_linked
                && eval_cad_expr(&ed.buffer)
                    .is_some_and(|v| (v - current_numeric_val).abs() < 1e-3);
            if unchanged_while_linked {
                tool.push_toast("Kept Dropper driver link", ShredderAccent::Green);
            } else {
                match apply_inline_constraint_edit_value(
                    tool,
                    ed.constraint_id,
                    ed.channel,
                    &ed.buffer,
                ) {
                    Ok(()) => tool.push_toast("Constraint updated", ShredderAccent::Green),
                    Err(msg) => {
                        tool.push_toast(msg, ShredderAccent::Red);
                        tool.inline_constraint_edit = Some(ed);
                    }
                }
            }
        }
    }

    Some(popup_rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad_tools::{PlaneDraftSession, SketchDraftSession};
    use crate::ui::setup_shredder_ui;

    #[test]
    fn bottom_bar_and_right_cards_stay_inside_bounds_and_toggle_cleanly() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let bottom_rect = Rect::from_min_max(pos2(360.0, 836.0), pos2(920.0, 884.0));
        let right_rect = Rect::from_min_max(pos2(1140.0, 110.0), pos2(1424.0, 884.0));

        let collect_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<Rect> {
            fn walk(s: &egui::Shape, out: &mut Vec<Rect>) {
                match s {
                    egui::Shape::Rect(rs) => out.push(rs.rect),
                    egui::Shape::Vec(v) => {
                        for child in v {
                            walk(child, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut acc = Vec::new();
            for cs in shapes {
                walk(&cs.shape, &mut acc);
            }
            acc
        };

        // 1. Observe mode -> bottom bar and right Create New menu both remain hidden!
        let mut tool = ActiveToolState {
            workspace_mode: 1,
            mode: BottomToolMode::Select,
            ..Default::default()
        };
        let mut out_obs = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_bottom_tool_bar(ui.ctx(), bottom_rect, &mut tool);
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[], &[], &[]);
            },
        );
        out_obs.textures_delta.clear();
        assert!(out_obs.shapes.is_empty());

        // 1b. Idle Edit/Sketch mode -> bottom bar empty; right card shows Create New inside right_rect!
        tool.workspace_mode = 2;
        let mut out_edit_idle = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_bottom_tool_bar(ui.ctx(), bottom_rect, &mut tool);
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_edit_idle.textures_delta.clear();
        assert!(!out_edit_idle.shapes.is_empty());
        assert!(collect_rects(&out_edit_idle.shapes).iter().all(|r| r.left() >= right_rect.left() - 0.5 && r.right() <= right_rect.right() + 0.5));

        // 2. Sketch Mode (active edit) -> bottom bar has 5 tools, Sketch Right Card fits inside right_rect
        tool.workspace_mode = 2;
        tool.mode = BottomToolMode::Sketch;
        let mut draft = SketchDraftSession::default();
        let p0 = draft.data.add_point(bevy::prelude::Vec3::ZERO);
        let p1 = draft.data.add_point(bevy::prelude::Vec3::X);
        let p2 = draft.data.add_point(bevy::prelude::Vec3::Y);
        let gid = draft
            .data
            .group_points(&[p0, p1, p2], Some(CurvePrimitiveKind::BezierHandles))
            .unwrap();
        draft.select_group(gid, false);
        tool.sketch_draft = Some(draft);

        let mut out = egui::FullOutput::default();
        for _ in 0..2 {
            out.textures_delta.clear();
            out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                    ..Default::default()
                },
                |ui| {
                    render_bottom_tool_bar(ui.ctx(), bottom_rect, &mut tool);
                    render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
                    render_viewport_tool_overlays(ui.ctx(), &tool, Some(bottom_rect.top()), None);
                },
            );
        }
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());

        // Verify Confirm/Cancel rest in circular fixed unhovered size (36px) and equidistant symmetric centers
        let all_rects = collect_rects(&out.shapes);
        let mut footer_btns: Vec<Rect> = all_rects
            .iter()
            .copied()
            .filter(|r| {
                r.left() >= right_rect.left()
                    && r.top() > right_rect.bottom() - 80.0
                    && (r.height() - 36.0).abs() < 1.0
            })
            .collect();
        footer_btns.sort_by(|a, b| a.center().x.partial_cmp(&b.center().x).unwrap());
        assert_eq!(
            footer_btns.len(),
            2,
            "expected Confirm & Cancel footer buttons; all right_rect rects={:?}",
            all_rects
                .iter()
                .filter(|r| r.left() >= right_rect.left() - 20.0)
                .collect::<Vec<_>>()
        );
        assert!(footer_btns.iter().all(|r| r.width() <= 37.0));

        // 3. Hovering Confirm must keep Cancel centered identically without shifting it!
        let confirm_center = footer_btns[0].center();
        let cancel_center_before = footer_btns[1].center().x;
        let mut out_hover = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                events: vec![egui::Event::PointerMoved(confirm_center)],
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_hover.textures_delta.clear();
        let mut hovered_footer: Vec<Rect> = collect_rects(&out_hover.shapes)
            .into_iter()
            .filter(|r| {
                r.left() >= right_rect.left()
                    && r.top() > right_rect.bottom() - 80.0
                    && (r.height() - 36.0).abs() < 1.0
            })
            .collect();
        hovered_footer.sort_by(|a, b| a.center().x.partial_cmp(&b.center().x).unwrap());
        assert_eq!(hovered_footer.len(), 2);
        assert!(
            (hovered_footer[1].center().x - cancel_center_before).abs() < 0.2,
            "Cancel moved when Confirm hovered! before={cancel_center_before} after={}",
            hovered_footer[1].center().x
        );

        // Verify unhovered Confirm rests in quiet surface color (not permanently green)
        let mut confirm_idle_fill = None;
        for clipped in &out.shapes {
            if let egui::epaint::Shape::Rect(r) = &clipped.shape
                && (r.rect.center() - confirm_center).length() < 1.5
                && (r.rect.height() - 36.0).abs() < 1.0
            {
                confirm_idle_fill = Some(r.fill);
            }
        }
        let pal = active_palette(&ctx);
        assert_ne!(confirm_idle_fill, Some(pal.accent_green));

        // 4. Contextual point X/Y/Z/Weight editor & Blend asymmetric layout never overflows right_rect!
        if let Some(ref mut sk) = tool.sketch_draft {
            sk.toggle_point_selection(p0, false);
        }
        let mut out_pt = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_pt.textures_delta.clear();
        assert!(!out_pt.shapes.is_empty());

        if let Some(ref mut sk) = tool.sketch_draft {
            let p3 = sk.data.add_point(Vec3::new(3.0, 0.0, 0.0));
            let p4 = sk.data.add_point(Vec3::new(5.0, 1.0, 0.0));
            let gid2 = sk
                .data
                .group_points(&[p3, p4], Some(CurvePrimitiveKind::Polyline))
                .unwrap();
            let bid = sk
                .data
                .create_blend_between_edges(
                    crate::cad_sketch::EdgeTargetRef::Segment(gid),
                    crate::cad_sketch::EdgeTargetRef::Segment(gid2),
                    2,
                    Vec3::Z,
                )
                .unwrap();
            sk.select_blend(bid);
        }
        let mut out_blend = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_blend.textures_delta.clear();
        let blend_rects = collect_rects(&out_blend.shapes);
        assert!(blend_rects.iter().all(|r| r.right() <= right_rect.right() + 0.5));
        assert!(blend_rects.iter().all(|r| r.left() >= right_rect.left() - 0.5));

        // 5. Datum Plane Right Card (bottom bar stays hidden) & verify all card shapes stay inside right_rect
        let saved_sketch = tool.sketch_draft.take();
        tool.mode = BottomToolMode::Plane;
        tool.plane_draft = Some(PlaneDraftSession::default());
        let mut out_plane = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_bottom_tool_bar(ui.ctx(), bottom_rect, &mut tool);
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_plane.textures_delta.clear();
        assert!(!out_plane.shapes.is_empty());
        let plane_rects: Vec<Rect> = collect_rects(&out_plane.shapes)
            .into_iter()
            .filter(|r| r.top() < bottom_rect.top() - 20.0)
            .collect();
        assert!(plane_rects.iter().all(|r| r.right() <= right_rect.right() + 0.5));
        assert!(all_rects.iter().filter(|r| r.left() >= right_rect.left() - 20.0).all(|r| r.right() <= right_rect.right() + 0.5));
        tool.sketch_draft = saved_sketch;

        // 6. Small viewport height -> scrollable Sketch Right Card clips cleanly & still stays inside right_rect!
        let small_right = Rect::from_min_max(pos2(1140.0, 110.0), pos2(1424.0, 560.0));
        tool.mode = BottomToolMode::Sketch;
        let mut out_small = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 560.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), small_right, &mut tool, &[], &[], &[]);
            },
        );
        out_small.textures_delta.clear();
        let small_rects = collect_rects(&out_small.shapes);
        assert!(small_rects.iter().all(|r| r.right() <= small_right.right() + 0.5));
        assert!(small_rects.iter().all(|r| r.left() >= small_right.left() - 0.5));

        // 7. Ruler / Constraints Right Card panel switches cleanly and stays within bounds
        if let Some(ref mut sk) = tool.sketch_draft {
            sk.subtool = SketchSubtool::Ruler;
            sk.active_workplane = WorkplaneKind::XY;
            sk.selected_points = vec![0, 1];
            let _ = sk.create_constraint_from_selection();
        }
        let mut out_ruler = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_bottom_tool_bar(ui.ctx(), bottom_rect, &mut tool);
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
                render_viewport_tool_overlays(ui.ctx(), &tool, Some(bottom_rect.top()), None);
            },
        );
        out_ruler.textures_delta.clear();
        let ruler_rects = collect_rects(&out_ruler.shapes);
        assert!(
            ruler_rects
                .iter()
                .filter(|r| r.left() >= right_rect.left() - 20.0)
                .all(|r| r.right() <= right_rect.right() + 0.5 && r.left() >= right_rect.left() - 0.5)
        );
    }

    #[test]
    fn sketch_items_tree_shift_range_and_ctrl_toggle_match_explorer() {
        let mut sk = SketchDraftSession::default();
        let p0 = sk.data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = sk.data.add_point(Vec3::new(1.0, 0.0, 0.0));
        let p2 = sk.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        let p3 = sk.data.add_point(Vec3::new(3.0, 0.0, 0.0));
        let rows = vec![
            (format!("op:{p0}"), TreeRowKey::Point(p0)),
            (format!("op:{p1}"), TreeRowKey::Point(p1)),
            (format!("op:{p2}"), TreeRowKey::Point(p2)),
            (format!("op:{p3}"), TreeRowKey::Point(p3)),
        ];

        // Plain click P1 -> Shift-click P4 selects [P1..P4]
        apply_sketch_tree_click(&mut sk, &rows, 0, &rows[0].0, rows[0].1, false, false);
        assert_eq!(sk.selected_points, vec![p0]);
        apply_sketch_tree_click(&mut sk, &rows, 3, &rows[3].0, rows[3].1, true, false);
        assert_eq!(sk.selected_points, vec![p0, p1, p2, p3]);
        // Adjust Shift range back to P3 while anchor stays P1 -> [P1, P2, P3]
        apply_sketch_tree_click(&mut sk, &rows, 2, &rows[2].0, rows[2].1, true, false);
        assert_eq!(sk.selected_points, vec![p0, p1, p2]);
        // Ctrl-click P2 toggles only P2 off -> [P1, P3]
        apply_sketch_tree_click(&mut sk, &rows, 1, &rows[1].0, rows[1].1, false, true);
        assert_eq!(sk.selected_points, vec![p0, p2]);
    }

    #[test]
    fn inline_constraint_editor_and_dropper_pick_labels_work_cleanly() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut tool = ActiveToolState::default();
        tool.workspace_mode = 2;
        tool.mode = BottomToolMode::Sketch;

        let mut sk = SketchDraftSession::default();
        sk.data.support = SketchPlaneSupport::XY;
        let p0 = sk.data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = sk.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        sk.data.constraints.push(crate::cad_sketch::SketchConstraint {
            id: 1,
            kind: SketchConstraintKind::Fixed,
            pt_a: ConstraintAnchor::Point(p0),
            fixed_pos: [0.0, 0.0, 0.0],
            ..Default::default()
        });
        sk.data.constraints.push(crate::cad_sketch::SketchConstraint {
            id: 2,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p1),
            direct: true,
            target_direct: 2.0,
            ref_direct: Some(crate::cad_sketch::ConstraintValueRef {
                source_id: 99,
                source_channel: ConstraintChannel::Direct,
                negated: false,
            }),
            ..Default::default()
        });
        sk.subtool = SketchSubtool::Ruler;
        sk.selected_constraint_id = Some(2);
        sk.picking_constraint_driver = Some((2, ConstraintChannel::Direct));
        tool.sketch_draft = Some(sk);

        tool.inline_constraint_edit = Some(crate::cad_tools::InlineConstraintEdit {
            constraint_id: 2,
            channel: ConstraintChannel::Direct,
            screen_pos: pos2(520.0, 420.0),
            buffer: "5.50".to_owned(),
            select_all_on_focus: true,
        });

        let right_rect = Rect::from_min_max(pos2(1140.0, 110.0), pos2(1424.0, 820.0));
        let mut inline_rect = None;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
                inline_rect = render_inline_constraint_editor(ui.ctx(), &mut tool, None);
            },
        );
        out.textures_delta.clear();
        let ir = inline_rect.expect("inline constraint popup rendered");
        assert!(ir.width() >= 230.0 && ir.height() >= 26.0);
        assert!(ir.right() <= 1440.0 && ir.left() >= 0.0);
        let inline_pill_rects: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.rect.width() >= 30.0
                        && r.rect.width() <= 140.0
                        && ir.contains(r.rect.center()) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        for i in 0..inline_pill_rects.len() {
            for j in (i + 1)..inline_pill_rects.len() {
                let a = inline_pill_rects[i];
                let b = inline_pill_rects[j];
                if (a.center().y - b.center().y).abs() < 6.0 && (a.width() - b.width()).abs() < 90.0 {
                    assert!(
                        a.intersect(b).area() < 1.0,
                        "Inline buttons/field overlapped: {a:?} vs {b:?}"
                    );
                }
            }
        }

        let right_shapes: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.rect.left() >= right_rect.left() - 20.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(
            right_shapes
                .iter()
                .all(|r| r.right() <= right_rect.right() + 0.5 && r.left() >= right_rect.left() - 0.5),
            "Dropper Picking pill overflowed right card bounds"
        );

        apply_inline_constraint_edit_value(&mut tool, 2, ConstraintChannel::Direct, "5.50")
            .expect("apply inline edit");
        let sk_after = tool.sketch_draft.as_ref().unwrap();
        let cn = sk_after.data.constraints.iter().find(|c| c.id == 2).unwrap();
        assert!((cn.target_direct - 5.5).abs() < 1e-4);
        assert!(cn.ref_direct.is_none());
        let pts = sk_after.data.vec3_points();
        assert!(((pts[p1] - pts[p0]).length() - 5.5).abs() < 1e-3);
        assert_eq!(tool.pending_ui_undo_diff.len(), 1);
    }

    #[test]
    fn draw_primitive_ui_and_single_axis_ruler_stay_in_bounds() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut tool = ActiveToolState {
            workspace_mode: 2,
            mode: BottomToolMode::Sketch,
            ..Default::default()
        };
        let mut sk = SketchDraftSession::default();
        sk.subtool = SketchSubtool::Draw;
        sk.draw_tool = DrawToolKind::Polygon;
        sk.polygon_sides = 8;
        sk.active_workplane = WorkplaneKind::XY;
        let _p0 = sk.data.add_point(Vec3::ZERO);
        let _p1 = sk.data.add_point(Vec3::new(3.0, 2.0, 0.0));
        tool.sketch_draft = Some(sk);

        let right_rect = Rect::from_min_max(pos2(1140.0, 110.0), pos2(1424.0, 860.0));
        let mut out_draw = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_draw.textures_delta.clear();

        if let Some(ref mut s) = tool.sketch_draft {
            s.subtool = SketchSubtool::Ruler;
            s.toggle_ruler_anchor_selection(ConstraintAnchor::Point(0), false);
            s.toggle_ruler_anchor_selection(ConstraintAnchor::Point(1), true);
            let _ = s.create_constraint_from_selection_in_workplane(WorkplaneKind::XY);
        }
        let mut out_ruler = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_right_tool_card(ui.ctx(), right_rect, &mut tool, &[]);
            },
        );
        out_ruler.textures_delta.clear();
        let ruler_rects: Vec<Rect> = out_ruler
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.rect.left() >= right_rect.left() - 20.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(
            ruler_rects
                .iter()
                .all(|r| r.right() <= right_rect.right() + 0.5 && r.left() >= right_rect.left() - 0.5)
        );

        // Ensure Polygon `+` button and `Points` / `CircleEllipse` / `Offset & Mirror` controls stay inside right_rect
        let draw_rects: Vec<Rect> = out_draw
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.rect.left() >= right_rect.left() - 20.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(
            draw_rects
                .iter()
                .all(|r| r.right() <= right_rect.right() + 0.5 && r.left() >= right_rect.left() - 0.5),
            "Polygon/Draw/+ controls overflowed right card bounds"
        );
    }
}
