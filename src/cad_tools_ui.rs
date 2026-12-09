use bevy::prelude::Vec3;
use bevy_egui::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Margin, Pos2, Rect, Sense,
    Stroke, StrokeKind, UiBuilder, pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::cad_plane::{DatumPlaneAttachMode, DatumPlaneData};
use crate::cad_sketch::{
    BezierHandleMode, ChainMode, CurvePrimitiveKind, CurveSegment, EdgeTargetRef, HandleTarget,
    SketchPlaneSupport, format_knots_list, parse_knots_str,
};
use crate::cad_tools::{
    ActiveToolState, AxisDir, BottomToolMode, SketchDraftSession, SketchSelectionFocus,
    SketchSubtool, SnapKind, selected_bezier_handle_world,
};
use crate::ui::{
    DropdownPlacement, ExpandMode, ShredderAccent, ShredderBadge, ShredderButton,
    ShredderDropdown, ShredderNumberField, ShredderPillButton, ShredderSwitch, ShredderTextField,
    active_palette, icon_font, lerp_color, metrics, shredder_divider, text_font,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReorderKind {
    PointInSegment(u64),
    SegmentInChain(u64),
    OpenPoint(usize),
}

#[derive(Clone, Copy)]
struct ReorderDragState {
    kind: ReorderKind,
    from_idx: usize,
}

/// Renders the floating Bottom Capsule Bar:
/// - Empty during Observe Mode (clean viewport inspection).
/// - Strictly the three primary modes (`Select`, `Draw`, `Plane`) centered with fixed slots during Sketch Mode.
pub fn render_bottom_tool_bar(ctx: &egui::Context, bottom_rect: Rect, tool: &mut ActiveToolState) {
    if !tool.in_edit_workspace() {
        return;
    }

    let is_draw_active = tool.mode == BottomToolMode::Sketch
        && tool
            .sketch_draft
            .as_ref()
            .is_some_and(|s| s.subtool == SketchSubtool::Draw);
    let is_select_active = tool.mode == BottomToolMode::Select
        || (tool.mode == BottomToolMode::Sketch
            && tool
                .sketch_draft
                .as_ref()
                .is_some_and(|s| s.subtool == SketchSubtool::Select));
    let is_plane_active = tool.mode == BottomToolMode::Plane;

    let btn_h = (bottom_rect.height() - 12.0).clamp(28.0, 38.0);
    let gap = ((bottom_rect.width() - 48.0 - btn_h * 3.0) * 0.5).clamp(22.0, btn_h * 1.45);
    let total_idle_w = btn_h * 3.0 + gap * 2.0;
    let lead = ((bottom_rect.width() - total_idle_w) * 0.5).max(16.0);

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
                        .active(is_select_active)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Select & Edit Objects, Points, Groups & Handles (Tab in Sketch)")
                        .show(ui)
                        .clicked()
                    {
                        if tool.mode == BottomToolMode::Sketch {
                            if let Some(ref mut sk) = tool.sketch_draft {
                                sk.finish_draw_stroke();
                                sk.subtool = SketchSubtool::Select;
                            }
                        } else if tool.mode != BottomToolMode::Select {
                            tool.switch_mode_requested = Some(BottomToolMode::Select);
                        }
                    }

                    if ShredderButton::new(icons::PEN_NIB, "Draw")
                        .accent(ShredderAccent::Blue)
                        .active(is_draw_active)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Place Sketch Points (Click in 3D · Select points & Group with J)")
                        .show(ui)
                        .clicked()
                    {
                        if tool.mode == BottomToolMode::Sketch {
                            if let Some(ref mut sk) = tool.sketch_draft {
                                sk.subtool = SketchSubtool::Draw;
                            }
                        } else {
                            tool.requested_sketch_subtool = Some(SketchSubtool::Draw);
                            tool.switch_mode_requested = Some(BottomToolMode::Sketch);
                        }
                    }

                    if ShredderButton::new(icons::PARALLELOGRAM, "Plane")
                        .accent(ShredderAccent::Blue)
                        .active(is_plane_active)
                        .height(btn_h)
                        .expand_mode(ExpandMode::FromCenter)
                        .tooltip("Datum Plane · Automated Multi-Reference Attachment")
                        .show(ui)
                        .clicked()
                    {
                        if is_plane_active {
                            tool.confirm_plane_requested = true;
                        } else {
                            tool.switch_mode_requested = Some(BottomToolMode::Plane);
                        }
                    }
                },
            );
        });
}

/// Renders the Right Floating Card context tool panel (`SKETCH` or `DATUM PLANE`).
pub fn render_right_tool_card(
    ctx: &egui::Context,
    right_rect: Rect,
    tool: &mut ActiveToolState,
    scene_planes: &[(String, DatumPlaneData, bool)],
) {
    match tool.mode {
        BottomToolMode::Select => {}
        BottomToolMode::Sketch => render_sketch_right_card(ctx, right_rect, tool, scene_planes),
        BottomToolMode::Plane => render_plane_right_card(ctx, right_rect, tool),
    }
}

fn render_card_shell<F>(
    ctx: &egui::Context,
    id_salt: &str,
    right_rect: Rect,
    title: &str,
    build_body: F,
) -> (bool, bool)
where
    F: FnOnce(&mut egui::Ui, Rect),
{
    let pal = active_palette(ctx);
    let mut confirmed = false;
    let mut cancelled = false;
    let pad = metrics::CARD_RADIUS;
    let inner = Rect::from_min_max(
        pos2(right_rect.left() + pad, right_rect.top() + pad),
        pos2(right_rect.right() - pad, right_rect.bottom() - pad),
    );
    if inner.width() < 120.0 || inner.height() < 140.0 {
        return (false, false);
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
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .font(text_font(16.0))
                            .strong()
                            .color(pal.text_primary),
                    );
                });
            });

            ui.scope_builder(UiBuilder::new().max_rect(body_rect), |ui| {
                ui.set_clip_rect(body_rect);
                ui.set_min_size(body_rect.size());
                ui.set_max_size(body_rect.size());
                build_body(ui, body_rect);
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

    (confirmed, cancelled)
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

    let mut snap_enabled = tool.snap_enabled;
    let mut toast_msg: Option<(String, ShredderAccent)> = None;

    let (confirmed, cancelled) = render_card_shell(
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
            ui.spacing_mut().item_spacing.y = 8.0;

            // --- TOP SECTION: Plane selector, Sketch Name, Snap switch ---
            let mut drop_idx = sk.data.support.dropdown_index();
            let prev_idx = drop_idx;
            let row_top = ui.allocate_ui_with_layout(
                vec2(content_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let drop_w = (content_w - 44.0).max(96.0);
                    ShredderDropdown::new(
                        "sketch_support_plane_drop",
                        &mut drop_idx,
                        SketchPlaneSupport::dropdown_labels(),
                    )
                    .width(drop_w)
                    .height(34.0)
                    .placement(DropdownPlacement::Below)
                    .show(ui);

                    ui.add_space(10.0);
                    if ShredderButton::new(icons::EYEDROPPER, "Pick")
                        .accent(ShredderAccent::Blue)
                        .selected(sk.eyedropper_active)
                        .active(sk.eyedropper_active)
                        .height(34.0)
                        .expand_mode(ExpandMode::FromCenter)
                        .clamp_right(true)
                        .tooltip("Eyedropper · Click any Datum Plane or Face to attach sketch")
                        .show(ui)
                        .clicked()
                    {
                        sk.eyedropper_active = !sk.eyedropper_active;
                    }
                },
            );
            let _ = row_top;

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
                            };
                            sk.data.project_all_points();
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

            if matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. }) || sk.eyedropper_active {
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

            ShredderTextField::new(&mut sk.name)
                .placeholder("Sketch Name")
                .width(content_w)
                .show(ui);

            ui.horizontal(|ui| {
                ui.set_width(content_w);
                ui.label(
                    egui::RichText::new("Snap")
                        .font(text_font(12.5))
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ShredderSwitch::new(&mut snap_enabled).size(24.0).show(ui);
                });
            });

            shredder_divider(ui);

            // --- MIDDLE SECTION (Biggest Expanded Area): SKETCH ITEMS ---
            let multi_edge_sel = sk.selected_edge_refs().len() >= 2
                && sk.selection_focus != SketchSelectionFocus::Points;
            let ctx_strip_h = if multi_edge_sel {
                92.0
            } else {
                match sk.selection_focus {
                    SketchSelectionFocus::None => 64.0,
                    SketchSelectionFocus::Group(gid) => {
                        match sk
                            .data
                            .segments
                            .iter()
                            .find(|s| s.id == gid)
                            .map(|s| s.effective_kind())
                        {
                            Some(CurvePrimitiveKind::BSplineNurbs) => 154.0,
                            Some(CurvePrimitiveKind::BezierNurbs) => 122.0,
                            _ => 86.0,
                        }
                    }
                    SketchSelectionFocus::Points => {
                        let has_extra = find_selected_spline_point_context(sk).is_some()
                            || sk.selected_points.len() >= 2
                            || (sk.selected_points.len() == 1
                                && sk
                                    .data
                                    .find_common_edge_for_points(&sk.selected_points, Vec3::Z, 0.35)
                                    .is_some());
                        if has_extra { 166.0 } else { 126.0 }
                    }
                    SketchSelectionFocus::Handle => 156.0,
                    SketchSelectionFocus::Chain(_) => 158.0,
                    SketchSelectionFocus::Blend(_) => 152.0,
                    SketchSelectionFocus::Trim(_) => 128.0,
                    SketchSelectionFocus::Split(_) | SketchSelectionFocus::SplitPiece { .. } => {
                        128.0
                    }
                }
            };
            let open_pts = sk.data.open_point_indices();
            let top_seg_count = {
                let chained = sk.data.chained_segment_ids();
                let split_hosted = sk.data.split_hosted_segments();
                sk.data
                    .segments
                    .iter()
                    .filter(|s| !chained.contains(&s.id) && !split_hosted.contains(&s.id))
                    .count()
            };
            let item_count = sk.data.chains.len()
                + sk.data.splits.len()
                + sk.data.trims.len()
                + sk.data.blends.len()
                + top_seg_count
                + open_pts.len();
            let can_group = sk.selected_edge_refs().len() >= 2
                || !sk.selected_points.is_empty();
            let group_btn_lbl = if multi_edge_sel { "Chain (J)" } else { "Group (J)" };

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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if can_group
                        && ShredderPillButton::new(group_btn_lbl)
                            .accent(ShredderAccent::Blue)
                            .height(22.0)
                            .show(ui)
                            .clicked()
                    {
                        match sk.group_selection() {
                            Ok(msg) => toast_msg = Some((msg, ShredderAccent::Green)),
                            Err(err) => toast_msg = Some((err.to_owned(), ShredderAccent::Blue)),
                        }
                    }
                });
            });

            let list_avail_h = (ui.available_height() - ctx_strip_h - 16.0).max(88.0);
            Frame::NONE
                .fill(pal.card_bottom)
                .corner_radius(CornerRadius::from(14.0))
                .inner_margin(Margin::same(8))
                .stroke(Stroke::NONE)
                .show(ui, |ui| {
                    let box_w = (content_w - 16.0).max(110.0);
                    ui.set_min_size(vec2(box_w, (list_avail_h - 16.0).max(72.0)));
                    ui.set_max_size(vec2(box_w, (list_avail_h - 16.0).max(72.0)));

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
                                        "Use Draw to click & place points in 3D, then select & Group (J)",
                                    )
                                    .font(text_font(11.0))
                                    .color(pal.text_muted),
                                );
                            } else {
                                render_sketch_items_tree(ui, inner_w, sk, &mut toast_msg);
                            }
                        });
                });

            // --- BOTTOM CONTEXTUAL STRIP (Quiet until clicked) ---
            shredder_divider(ui);
            render_contextual_bottom_strip(ui, content_w, ctx_strip_h - 8.0, sk, &mut toast_msg);
        },
    );

    tool.snap_enabled = snap_enabled;
    if let Some((msg, acc)) = toast_msg {
        tool.push_toast(msg, acc);
    }
    if confirmed {
        tool.confirm_sketch_requested = true;
    } else if cancelled {
        tool.cancel_sketch_requested = true;
    }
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
    let ptr_y = ptr_pos.map(|p| p.y);
    let additive = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl);

    let chain_snapshot = sk.data.chains.clone();
    let split_snapshot = sk.data.splits.clone();
    let trim_snapshot = sk.data.trims.clone();
    let blend_snapshot = sk.data.blends.clone();
    let seg_snapshot = sk.data.segments.clone();
    let chained_ids = sk.data.chained_segment_ids();
    let split_hosted_ids = sk.data.split_hosted_segments();
    let open_pts = sk.data.open_point_indices();

    let mut toggle_chain_expand: Option<u64> = None;
    let mut toggle_split_expand: Option<u64> = None;
    let mut toggle_seg_expand: Option<u64> = None;
    let mut clicked_chain: Option<u64> = None;
    let mut clicked_split: Option<u64> = None;
    let mut clicked_split_piece: Option<(u64, usize)> = None;
    let mut clicked_trim: Option<u64> = None;
    let mut clicked_blend: Option<u64> = None;
    let mut clicked_seg: Option<u64> = None;
    let mut clicked_point: Option<usize> = None;
    let mut ungroup_chain: Option<u64> = None;
    let mut ungroup_split: Option<u64> = None;
    let mut ungroup_trim: Option<u64> = None;
    let mut ungroup_blend: Option<u64> = None;
    let mut remove_seg: Option<u64> = None;
    let mut pending_reorder: Option<(ReorderKind, usize, usize)> = None;
    let mut pending_insert_open: Option<(u64, usize, Option<usize>)> = None;

    let open_drag_pt = match drag_state {
        Some(ReorderDragState {
            kind: ReorderKind::OpenPoint(pt_idx),
            ..
        }) => Some(pt_idx),
        _ => None,
    };

    // 1. Level-2 Chains (containing Child Curve Groups / Split Pieces)
    for (ci, ch) in chain_snapshot.iter().enumerate() {
        let ch_sel = sk.selected_chain_ids.contains(&ch.id)
            || sk.selection_focus == SketchSelectionFocus::Chain(ch.id);
        let title = format!("Chain #{} · {}", ci + 1, ch.mode.label());
        let (exp_clicked, row_resp, rm_clicked, _) = paint_group_header_row(
            ui,
            width,
            ("ch_row", ch.id),
            ch.expanded,
            icons::LINK,
            &title,
            ch.closed,
            ch_sel,
            false,
        );
        if exp_clicked {
            toggle_chain_expand = Some(ch.id);
        } else if rm_clicked {
            ungroup_chain = Some(ch.id);
        } else if row_resp.clicked() {
            clicked_chain = Some(ch.id);
        }

        if ch.expanded {
            let mut member_row_rects: Vec<(usize, Rect)> = Vec::new();
            let members = ch.effective_members();
            for (local_si, mref) in members.iter().enumerate() {
                match *mref {
                    EdgeTargetRef::Segment(sid) => {
                        let Some(seg) = seg_snapshot.iter().find(|s| s.id == sid) else {
                            continue;
                        };
                        let (exp_s, resp_s, rm_s, row_r) = paint_child_segment_row(
                            ui,
                            width,
                            ch.id,
                            seg,
                            local_si,
                            sk.selected_group_ids.contains(&seg.id)
                                || sk.selection_focus == SketchSelectionFocus::Group(seg.id),
                        );
                        member_row_rects.push((local_si, row_r));
                        if resp_s.drag_started() {
                            drag_state = Some(ReorderDragState {
                                kind: ReorderKind::SegmentInChain(ch.id),
                                from_idx: local_si,
                            });
                        }
                        if exp_s {
                            toggle_seg_expand = Some(seg.id);
                        } else if rm_s {
                            remove_seg = Some(seg.id);
                        } else if resp_s.clicked() {
                            clicked_seg = Some(seg.id);
                        }

                        let inserted_in_children = if seg.expanded {
                            render_group_points_rows(
                                ui,
                                width,
                                seg,
                                24.0,
                                sk,
                                &mut drag_state,
                                &mut clicked_point,
                                &mut pending_reorder,
                                &mut pending_insert_open,
                                primary_down,
                                ptr_pos,
                            )
                        } else {
                            false
                        };
                        if !inserted_in_children
                            && pending_insert_open.is_none()
                            && let Some(pt_idx) = open_drag_pt
                            && ptr_pos.is_some_and(|p| row_r.contains(p))
                        {
                            ui.painter().rect_stroke(
                                row_r,
                                CornerRadius::from(7.0),
                                Stroke::new(1.5, pal.accent_green),
                                StrokeKind::Inside,
                            );
                            if !primary_down {
                                pending_insert_open = Some((seg.id, pt_idx, None));
                                drag_state = None;
                            }
                        }
                    }
                    EdgeTargetRef::SplitPiece {
                        split_id,
                        piece_idx,
                    } => {
                        let is_sel = sk
                            .selected_split_pieces
                            .contains(&(split_id, piece_idx))
                            || sk.selection_focus
                                == SketchSelectionFocus::SplitPiece {
                                    split_id,
                                    piece_idx,
                                };
                        let row_w = (width - 12.0).max(86.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(row_w, 24.0), Sense::click());
                            member_row_rects.push((local_si, rect));
                            let bg = if is_sel {
                                lerp_color(pal.surface_hover, pal.accent_primary, 0.28)
                            } else if resp.hovered() {
                                pal.surface_hover
                            } else {
                                pal.surface.gamma_multiply(0.5)
                            };
                            ui.painter().rect_filled(rect, CornerRadius::from(6.0), bg);
                            let lg = ui.painter().layout_no_wrap(
                                format!("{}. Split Pc {}", local_si + 1, piece_idx + 1),
                                text_font(11.5),
                                pal.text_primary,
                            );
                            ui.painter().galley(
                                pos2(rect.left() + 12.0, rect.center().y - lg.size().y * 0.5),
                                lg,
                                pal.text_primary,
                            );
                            if resp.clicked() {
                                clicked_split_piece = Some((split_id, piece_idx));
                            }
                        });
                    }
                    EdgeTargetRef::Chain(_) => {}
                }
            }

            if let Some(ds) = drag_state
                && ds.kind == ReorderKind::SegmentInChain(ch.id)
                && !member_row_rects.is_empty()
            {
                let target =
                    compute_drop_slot_and_paint(ui, &member_row_rects, ptr_y, pal.accent_primary);
                if !primary_down {
                    let to_idx =
                        target_index_after_remove(ds.from_idx, target, member_row_rects.len());
                    if to_idx != ds.from_idx {
                        pending_reorder =
                            Some((ReorderKind::SegmentInChain(ch.id), ds.from_idx, to_idx));
                    }
                    drag_state = None;
                }
            }
        }
    }

    // 1b. Group-of-Groups: Splits, Trims, Blends
    for (si, sp) in split_snapshot.iter().enumerate() {
        let sp_sel = sk.selection_focus == SketchSelectionFocus::Split(sp.id)
            || matches!(
                sk.selection_focus,
                SketchSelectionFocus::SplitPiece { split_id, .. } if split_id == sp.id
            );
        let piece_cnt = sp.split_points.len() + 1;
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
            clicked_split = Some(sp.id);
        }

        if sp.expanded {
            for p_i in 0..piece_cnt {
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
                        format!("Piece {} (Dotted)", p_i + 1)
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
                        clicked_split_piece = Some((sp.id, p_i));
                    }
                });
            }
            for &pi in &sp.split_points {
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
                        format!("Pin Pt {} · t={:.2}", pi + 1, t_val),
                        text_font(11.0),
                        pal.text_muted,
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 10.0, rect.center().y - lg.size().y * 0.5),
                        lg,
                        pal.text_muted,
                    );
                    if resp.clicked() {
                        clicked_point = Some(pi);
                    }
                });
            }
        }
    }

    for (ti, tr) in trim_snapshot.iter().enumerate() {
        let tr_sel = sk.selection_focus == SketchSelectionFocus::Trim(tr.id);
        let title = format!(
            "Trim #{} · Pt {}–{}",
            ti + 1,
            tr.pt_a + 1,
            tr.pt_b + 1
        );
        let (_, row_resp, rm_clicked, _) = paint_group_header_row(
            ui,
            width,
            ("tr_row", tr.id),
            false,
            icons::ERASER,
            &title,
            false,
            tr_sel,
            false,
        );
        if rm_clicked {
            ungroup_trim = Some(tr.id);
        } else if row_resp.clicked() {
            clicked_trim = Some(tr.id);
        }
    }

    for (bi, bl) in blend_snapshot.iter().enumerate() {
        let bl_sel = sk.selection_focus == SketchSelectionFocus::Blend(bl.id);
        let title = format!("Blend #{} · G{}/G{}", bi + 1, bl.continuity_a, bl.continuity_b);
        let (_, row_resp, rm_clicked, _) = paint_group_header_row(
            ui,
            width,
            ("bl_row", bl.id),
            false,
            icons::BEZIER_CURVE,
            &title,
            false,
            bl_sel,
            false,
        );
        if rm_clicked {
            ungroup_blend = Some(bl.id);
        } else if row_resp.clicked() {
            clicked_blend = Some(bl.id);
        }
    }

    // 2. Top-level Curve Groups (not inside Chains or Splits)
    let mut group_counter = 0usize;
    for seg in &seg_snapshot {
        if chained_ids.contains(&seg.id) || split_hosted_ids.contains(&seg.id) {
            continue;
        }
        group_counter += 1;
        let seg_sel = sk.selected_group_ids.contains(&seg.id)
            || sk.selection_focus == SketchSelectionFocus::Group(seg.id);
        let eff_kind = seg.effective_kind();
        let has_trim = sk
            .data
            .trims
            .iter()
            .any(|t| t.host == Some(EdgeTargetRef::Segment(seg.id)));
        let trim_tag = if has_trim { " · Trim" } else { "" };
        let title = format!(
            "Group #{} · {} ({}){}",
            group_counter,
            eff_kind.short_label(),
            seg.point_indices.len(),
            trim_tag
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
        if exp_clicked {
            toggle_seg_expand = Some(seg.id);
        } else if rm_clicked {
            remove_seg = Some(seg.id);
        } else if row_resp.clicked() {
            clicked_seg = Some(seg.id);
        }

        let inserted_in_children = if seg.expanded {
            render_group_points_rows(
                ui,
                width,
                seg,
                14.0,
                sk,
                &mut drag_state,
                &mut clicked_point,
                &mut pending_reorder,
                &mut pending_insert_open,
                primary_down,
                ptr_pos,
            )
        } else {
            false
        };

        if !inserted_in_children
            && pending_insert_open.is_none()
            && let Some(pt_idx) = open_drag_pt
            && ptr_pos.is_some_and(|p| header_rect.contains(p))
        {
            ui.painter().rect_stroke(
                header_rect,
                CornerRadius::from(8.0),
                Stroke::new(1.5, pal.accent_green),
                StrokeKind::Inside,
            );
            if !primary_down {
                pending_insert_open = Some((seg.id, pt_idx, None));
                drag_state = None;
            }
        }
    }

    // 3. Loose Open Points (not inside any Curve Group — draggable into any Group!)
    for &pt_idx in &open_pts {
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
            clicked_point = Some(pt_idx);
        }
    }

    if !primary_down {
        drag_state = None;
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(drag_mem_id, drag_state));

    if let Some(cid) = toggle_chain_expand
        && let Some(ch) = sk.data.chains.iter_mut().find(|c| c.id == cid)
    {
        ch.expanded = !ch.expanded;
    }
    if let Some(sid) = toggle_split_expand
        && let Some(sp) = sk.data.splits.iter_mut().find(|s| s.id == sid)
    {
        sp.expanded = !sp.expanded;
    }
    if let Some(sid) = toggle_seg_expand
        && let Some(sg) = sk.data.segments.iter_mut().find(|s| s.id == sid)
    {
        sg.expanded = !sg.expanded;
    }
    if let Some(cid) = ungroup_chain
        && sk.data.ungroup_chain(cid)
    {
        sk.selected_chain_ids.retain(|&id| id != cid);
        if sk.selection_focus == SketchSelectionFocus::Chain(cid) {
            sk.selection_focus = SketchSelectionFocus::None;
        }
        *toast_msg = Some(("Chain ungrouped".to_owned(), ShredderAccent::Blue));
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
        *toast_msg = Some(("Split ungrouped".to_owned(), ShredderAccent::Blue));
    }
    if let Some(tid) = ungroup_trim
        && sk.data.ungroup_trim(tid)
    {
        if sk.selection_focus == SketchSelectionFocus::Trim(tid) {
            sk.selection_focus = SketchSelectionFocus::None;
        }
        *toast_msg = Some(("Restored trimmed edge".to_owned(), ShredderAccent::Blue));
    }
    if let Some(bid) = ungroup_blend
        && sk.data.ungroup_blend(bid)
    {
        if sk.selection_focus == SketchSelectionFocus::Blend(bid) {
            sk.selection_focus = SketchSelectionFocus::None;
        }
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
    if let Some((seg_id, pt_idx, slot)) = pending_insert_open {
        if sk.data.insert_open_point_into_segment(seg_id, pt_idx, slot) {
            sk.select_group(seg_id, false);
            *toast_msg = Some((
                format!("Inserted Point {} into group", pt_idx + 1),
                ShredderAccent::Green,
            ));
        }
    } else if let Some(cid) = clicked_chain {
        sk.select_chain(cid, additive);
        sk.subtool = SketchSubtool::Select;
    } else if let Some(sid) = clicked_split {
        sk.select_split(sid);
        sk.subtool = SketchSubtool::Select;
    } else if let Some((sid, p_idx)) = clicked_split_piece {
        sk.select_split_piece(sid, p_idx, additive);
        sk.subtool = SketchSubtool::Select;
    } else if let Some(tid) = clicked_trim {
        sk.select_trim(tid);
        sk.subtool = SketchSubtool::Select;
    } else if let Some(bid) = clicked_blend {
        sk.select_blend(bid);
        sk.subtool = SketchSubtool::Select;
    } else if let Some(sid) = clicked_seg {
        sk.select_group(sid, additive);
        sk.subtool = SketchSubtool::Select;
    } else if let Some(pi) = clicked_point {
        sk.toggle_point_selection(pi, additive);
        sk.subtool = SketchSubtool::Select;
    }
    if let Some((kind, from_i, to_i)) = pending_reorder {
        match kind {
            ReorderKind::PointInSegment(sid) => {
                if sk.data.reorder_point_in_segment(sid, from_i, to_i) {
                    *toast_msg = Some(("Reordered group point".to_owned(), ShredderAccent::Blue));
                }
            }
            ReorderKind::SegmentInChain(cid) => {
                if sk.data.reorder_segment_in_chain(cid, from_i, to_i) {
                    *toast_msg = Some(("Reordered chain curve".to_owned(), ShredderAccent::Blue));
                }
            }
            ReorderKind::OpenPoint(_) => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_group_points_rows(
    ui: &mut egui::Ui,
    width: f32,
    seg: &CurveSegment,
    indent: f32,
    sk: &SketchDraftSession,
    drag_state: &mut Option<ReorderDragState>,
    clicked_point: &mut Option<usize>,
    pending_reorder: &mut Option<(ReorderKind, usize, usize)>,
    pending_insert_open: &mut Option<(u64, usize, Option<usize>)>,
    primary_down: bool,
    ptr_pos: Option<Pos2>,
) -> bool {
    let pal = active_palette(ui.ctx());
    let is_spline = seg.effective_kind().is_spline_with_handles();
    let mut pt_row_rects: Vec<(usize, Rect)> = Vec::new();
    let row_w = (width - indent).max(80.0);

    for (local_i, &pt_idx) in seg.point_indices.iter().enumerate() {
        let pt_sel = sk.selected_points.contains(&pt_idx)
            && sk.selection_focus == SketchSelectionFocus::Points;
        let is_dragged = drag_state
            .is_some_and(|d| d.kind == ReorderKind::PointInSegment(seg.id) && d.from_idx == local_i);

        let row_rect_outer = ui
            .horizontal(|ui| {
                ui.add_space(indent);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(row_w, 24.0), Sense::click_and_drag());
                pt_row_rects.push((local_i, rect));
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                if resp.drag_started() {
                    *drag_state = Some(ReorderDragState {
                        kind: ReorderKind::PointInSegment(seg.id),
                        from_idx: local_i,
                    });
                }
                if resp.clicked() {
                    *clicked_point = Some(pt_idx);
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
                        format!("×{ref_cnt}"),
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
                rect
            })
            .inner;
        let _ = row_rect_outer;
    }

    let ptr_y = ptr_pos.map(|p| p.y);
    if let Some(ds) = *drag_state
        && ds.kind == ReorderKind::PointInSegment(seg.id)
        && !pt_row_rects.is_empty()
    {
        let target = compute_drop_slot_and_paint(ui, &pt_row_rects, ptr_y, pal.accent_primary);
        if !primary_down {
            let to_idx = target_index_after_remove(ds.from_idx, target, pt_row_rects.len());
            if to_idx != ds.from_idx {
                *pending_reorder = Some((ReorderKind::PointInSegment(seg.id), ds.from_idx, to_idx));
            }
            *drag_state = None;
        }
        return false;
    }

    if let Some(ReorderDragState {
        kind: ReorderKind::OpenPoint(open_pt),
        ..
    }) = *drag_state
        && pending_insert_open.is_none()
        && let (Some((_, first_r)), Some((_, last_r))) = (pt_row_rects.first(), pt_row_rects.last())
    {
        let zone = Rect::from_min_max(
            pos2(first_r.left() - indent, first_r.top() - 4.0),
            pos2(last_r.right(), last_r.bottom() + 4.0),
        );
        if ptr_pos.is_some_and(|p| zone.contains(p)) {
            let slot = compute_drop_slot_and_paint(ui, &pt_row_rects, ptr_y, pal.accent_green);
            if !primary_down {
                *pending_insert_open = Some((seg.id, open_pt, Some(slot)));
                *drag_state = None;
            }
            return true;
        }
    }
    false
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

fn paint_child_segment_row(
    ui: &mut egui::Ui,
    width: f32,
    chain_id: u64,
    seg: &CurveSegment,
    local_si: usize,
    selected: bool,
) -> (bool, egui::Response, bool, Rect) {
    let pal = active_palette(ui.ctx());
    let indent = 12.0;
    let row_w = (width - indent).max(86.0);
    let mut row_rect = Rect::NOTHING;

    let (exp_clicked, body_resp, rm_clicked) = ui
        .horizontal(|ui| {
            ui.add_space(indent);
            let (rect, _) = ui.allocate_exact_size(vec2(row_w, 26.0), Sense::hover());
            row_rect = rect;

            let exp_rect = Rect::from_min_size(rect.min, vec2(20.0, 26.0));
            let rm_rect = Rect::from_min_size(pos2(rect.right() - 22.0, rect.top()), vec2(22.0, 26.0));
            let body_r = Rect::from_min_max(
                pos2(exp_rect.right(), rect.top()),
                pos2(rm_rect.left(), rect.bottom()),
            );

            let exp_resp = ui.interact(
                exp_rect,
                ui.make_persistent_id(("ch_seg_exp", chain_id, seg.id)),
                Sense::click(),
            );
            let body_resp = ui.interact(
                body_r,
                ui.make_persistent_id(("ch_seg_body", chain_id, seg.id)),
                Sense::click_and_drag(),
            );
            let rm_resp = ui.interact(
                rm_rect,
                ui.make_persistent_id(("ch_seg_rm", chain_id, seg.id)),
                Sense::click(),
            );

            if exp_resp.hovered() || body_resp.hovered() || rm_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let bg = if selected {
                lerp_color(pal.surface_hover, pal.accent_primary, 0.28)
            } else if exp_resp.hovered() || body_resp.hovered() || rm_resp.hovered() {
                pal.surface_hover
            } else {
                pal.surface.gamma_multiply(0.5)
            };
            ui.painter().rect_filled(rect, CornerRadius::from(7.0), bg);

            let caret = if seg.expanded {
                icons::CARET_DOWN
            } else {
                icons::CARET_RIGHT
            };
            let cg = ui.painter().layout_no_wrap(caret.to_owned(), icon_font(10.5), pal.text_muted);
            ui.painter().galley(exp_rect.center() - cg.size() * 0.5, cg, pal.text_muted);

            let grip_g = ui.painter().layout_no_wrap(
                icons::DOTS_SIX_VERTICAL.to_owned(),
                icon_font(10.5),
                pal.text_muted,
            );
            ui.painter().galley(
                pos2(body_r.left() + 2.0, body_r.center().y - grip_g.size().y * 0.5),
                grip_g,
                pal.text_muted,
            );

            let eff = seg.effective_kind();
            let lbl = format!(
                "{}. {} ({})",
                local_si + 1,
                eff.short_label(),
                seg.point_indices.len()
            );
            let lg = ui.painter().layout_no_wrap(lbl, text_font(11.5), pal.text_primary);
            ui.painter()
                .with_clip_rect(Rect::from_min_max(pos2(body_r.left() + 16.0, body_r.top()), body_r.max))
                .galley(pos2(body_r.left() + 16.0, body_r.center().y - lg.size().y * 0.5), lg, pal.text_primary);

            let rm_col = if rm_resp.hovered() { pal.accent_red } else { pal.text_muted };
            let rg = ui.painter().layout_no_wrap(icons::TRASH.to_owned(), icon_font(11.0), rm_col);
            ui.painter().galley(rm_rect.center() - rg.size() * 0.5, rg, rm_col);

            (exp_resp.clicked(), body_resp, rm_resp.clicked())
        })
        .inner;

    (exp_clicked, body_resp, rm_clicked, row_rect)
}

enum SelectedPointSplineContext {
    Segment(u64, usize),
    Chain(u64, usize),
}

fn find_selected_spline_point_context(sk: &SketchDraftSession) -> Option<SelectedPointSplineContext> {
    if sk.selection_focus != SketchSelectionFocus::Points {
        return None;
    }
    let pt_idx = sk.last_active_point?;
    let pts = sk.data.vec3_points();
    for ch in &sk.data.chains {
        if ch.mode == ChainMode::Spline
            && let Some(c_pts) = sk.data.chain_ordered_points(ch.id, &pts)
            && c_pts.len() >= 3
            && c_pts.contains(&pt_idx)
        {
            return Some(SelectedPointSplineContext::Chain(ch.id, pt_idx));
        }
    }
    let chained = sk.data.chained_segment_ids();
    for seg in &sk.data.segments {
        let inside_spline_chain = chained.contains(&seg.id)
            && sk
                .data
                .find_chain_of_segment(seg.id)
                .is_some_and(|cid| {
                    sk.data
                        .chains
                        .iter()
                        .any(|c| c.id == cid && c.mode == ChainMode::Spline)
                });
        if inside_spline_chain {
            continue;
        }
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
    height: f32,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    Frame::NONE
        .fill(pal.card_bottom.gamma_multiply(0.95))
        .corner_radius(CornerRadius::from(12.0))
        .inner_margin(Margin::same(8))
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let inner_w = (width - 16.0).max(100.0);
            let inner_h = (height - 16.0).max(46.0);
            ui.set_min_size(vec2(inner_w, inner_h));
            ui.set_max_size(vec2(inner_w, inner_h));
            ui.spacing_mut().item_spacing.y = 5.0;

            let sel_edges = sk.selected_edge_refs();
            if sel_edges.len() >= 2 && sk.selection_focus != SketchSelectionFocus::Points {
                ui.label(
                    egui::RichText::new(format!("{} CURVES SELECTED", sel_edges.len()))
                        .font(text_font(10.5))
                        .strong()
                        .color(pal.text_muted),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    if ShredderPillButton::new("Chain (J)")
                        .accent(ShredderAccent::Blue)
                        .height(26.0)
                        .show(ui)
                        .clicked()
                    {
                        match sk.group_selection() {
                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                            Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                        }
                    }
                    if sel_edges.len() == 2
                        && ShredderPillButton::new("Blend Curves")
                            .accent(ShredderAccent::Green)
                            .height(26.0)
                            .show(ui)
                            .clicked()
                    {
                        match sk.create_blend_from_selection(Vec3::Z) {
                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                            Err(e) => *toast_msg = Some((e.to_owned(), ShredderAccent::Blue)),
                        }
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
                                ui.add_enabled_ui(can_close, |ui| {
                                    if ShredderSwitch::new(&mut closed).size(20.0).show(ui).changed() {
                                        sk.data.toggle_segment_closed(gid);
                                    }
                                });
                                ui.label(
                                    egui::RichText::new("Closed")
                                        .font(text_font(11.0))
                                        .color(if can_close {
                                            pal.text_primary
                                        } else {
                                            pal.disabled_fg
                                        }),
                                );
                            });
                        });

                        if k_idx != prev_k
                            && let Some(&next_kind) =
                                CurvePrimitiveKind::GROUP_DROPDOWN_KINDS.get(k_idx)
                        {
                            sk.data.change_segment_kind(gid, next_kind);
                        }

                        if eff_kind == CurvePrimitiveKind::BezierNurbs {
                            let mut deg_f = seg_snap.bezier_degree as f32;
                            ui.horizontal(|ui| {
                                ui.set_width(inner_w);
                                if ShredderNumberField::new(&mut deg_f)
                                    .prefix("Deg ")
                                    .unit("")
                                    .range(1.0, 12.0)
                                    .speed(0.1)
                                    .decimals(0)
                                    .width(inner_w)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                    && let Some(seg) =
                                        sk.data.segments.iter_mut().find(|s| s.id == gid)
                                {
                                    seg.bezier_degree = (deg_f.round() as usize).clamp(1, 12);
                                }
                            });
                        } else if eff_kind == CurvePrimitiveKind::BSplineNurbs {
                            let max_d = pt_count.saturating_sub(1).max(1) as f32;
                            let mut deg_f = seg_snap.nurbs_degree as f32;
                            ui.horizontal(|ui| {
                                ui.set_width(inner_w);
                                let deg_w = (inner_w - 86.0).max(54.0);
                                if ShredderNumberField::new(&mut deg_f)
                                    .prefix("Deg ")
                                    .unit("")
                                    .range(1.0, max_d)
                                    .speed(0.1)
                                    .decimals(0)
                                    .width(deg_w)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                    && let Some(seg) =
                                        sk.data.segments.iter_mut().find(|s| s.id == gid)
                                {
                                    seg.nurbs_degree =
                                        (deg_f.round() as usize).clamp(1, max_d as usize);
                                }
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
                            render_knot_editor_row(ui, inner_w, gid, sk, toast_msg);
                        }
                    } else {
                        sk.selection_focus = SketchSelectionFocus::None;
                    }
                }
                SketchSelectionFocus::Chain(cid) => {
                    if let Some(ch_snap) = sk.data.chains.iter().find(|c| c.id == cid).cloned() {
                        let count = ch_snap.effective_members().len();
                        let mut m_idx = ChainMode::ALL
                            .iter()
                            .position(|&m| m == ch_snap.mode)
                            .unwrap_or(0);
                        let prev_m = m_idx;
                        let mut closed = ch_snap.closed;

                        ui.horizontal(|ui| {
                            ui.set_width(inner_w);
                            ui.label(
                                egui::RichText::new(format!("CHAIN · {count} EDGES"))
                                    .font(text_font(10.5))
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ShredderPillButton::new("Blend Gaps")
                                    .accent(ShredderAccent::Blue)
                                    .selected(ch_snap.auto_blend_gaps)
                                    .height(20.0)
                                    .show(ui)
                                    .clicked()
                                    && let Some(ch_mut) =
                                        sk.data.chains.iter_mut().find(|c| c.id == cid)
                                {
                                    ch_mut.auto_blend_gaps = !ch_mut.auto_blend_gaps;
                                }
                            });
                        });

                        ui.horizontal(|ui| {
                            ui.set_width(inner_w);
                            let drop_w = (inner_w - 86.0).max(88.0);
                            ui.push_id(cid, |ui| {
                                ShredderDropdown::new(
                                    "ctx_chain_mode",
                                    &mut m_idx,
                                    ChainMode::LABELS,
                                )
                                .width(drop_w)
                                .height(26.0)
                                .placement(DropdownPlacement::Below)
                                .show(ui);
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ShredderSwitch::new(&mut closed).size(20.0).show(ui).changed() {
                                    sk.data.toggle_chain_closed(cid);
                                }
                                ui.label(
                                    egui::RichText::new("Closed")
                                        .font(text_font(11.0))
                                        .color(pal.text_primary),
                                );
                            });
                        });

                        if m_idx != prev_m
                            && let Some(&next_mode) = ChainMode::ALL.get(m_idx)
                            && let Some(ch_mut) = sk.data.chains.iter_mut().find(|c| c.id == cid)
                        {
                            ch_mut.mode = next_mode;
                        }

                        let mut g_n = ch_snap.blend_continuity as f32;
                        let mut b_dist = ch_snap.blend_distance;
                        let half_w = ((inner_w - 6.0) * 0.5).floor().max(54.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if ShredderNumberField::new(&mut g_n)
                                .prefix("G ")
                                .unit("")
                                .range(0.0, 6.0)
                                .speed(0.1)
                                .decimals(0)
                                .width(half_w)
                                .height(26.0)
                                .enabled(ch_snap.auto_blend_gaps)
                                .show(ui)
                                .changed()
                                && let Some(ch_mut) = sk.data.chains.iter_mut().find(|c| c.id == cid)
                            {
                                ch_mut.blend_continuity = (g_n.round() as usize).clamp(0, 6);
                            }
                            if ShredderNumberField::new(&mut b_dist)
                                .prefix("Len ")
                                .unit("mm")
                                .range(0.01, 50.0)
                                .speed(0.02)
                                .decimals(2)
                                .width(half_w)
                                .height(26.0)
                                .enabled(ch_snap.auto_blend_gaps)
                                .show(ui)
                                .changed()
                                && let Some(ch_mut) = sk.data.chains.iter_mut().find(|c| c.id == cid)
                            {
                                ch_mut.blend_distance = b_dist.clamp(0.01, 50.0);
                            }
                        });
                    } else {
                        sk.selection_focus = SketchSelectionFocus::None;
                    }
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
                        } else {
                            let common_edge = sk.data.find_common_edge_for_points(
                                &sk.selected_points,
                                Vec3::Z,
                                0.35,
                            );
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
                                if sk.selected_points.len() == 2 && common_edge.is_some() {
                                    if ShredderPillButton::new("Trim")
                                        .accent(ShredderAccent::Blue)
                                        .height(24.0)
                                        .show(ui)
                                        .clicked()
                                    {
                                        match sk.create_trim_from_selection(Vec3::Z) {
                                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                            Err(e) => {
                                                *toast_msg =
                                                    Some((e.to_owned(), ShredderAccent::Blue));
                                            }
                                        }
                                    }
                                }
                                if common_edge.is_some() && !sk.selected_points.is_empty() {
                                    if ShredderPillButton::new("Split")
                                        .accent(ShredderAccent::Blue)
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
                                } else if two_edges.is_some() {
                                    if ShredderPillButton::new("Blend")
                                        .accent(ShredderAccent::Green)
                                        .height(24.0)
                                        .show(ui)
                                        .clicked()
                                    {
                                        match sk.create_blend_from_selection(Vec3::Z) {
                                            Ok(m) => *toast_msg = Some((m, ShredderAccent::Green)),
                                            Err(e) => {
                                                *toast_msg =
                                                    Some((e.to_owned(), ShredderAccent::Blue));
                                            }
                                        }
                                    }
                                }
                            });
                        }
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

                        let ctx_opt = match sh.target {
                            HandleTarget::Segment(sid) => {
                                Some(SelectedPointSplineContext::Segment(sid, sh.point_idx))
                            }
                            HandleTarget::Chain(cid) => {
                                Some(SelectedPointSplineContext::Chain(cid, sh.point_idx))
                            }
                            _ => None,
                        };
                        if let Some(ctx_pt) = ctx_opt {
                            render_spline_handle_mode_pills(ui, sk, ctx_pt, toast_msg);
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
                SketchSelectionFocus::Trim(tid) => {
                    render_trim_strip(ui, inner_w, tid, sk, toast_msg);
                }
                SketchSelectionFocus::Split(sid) => {
                    render_split_strip(ui, inner_w, sid, sk, toast_msg);
                }
                SketchSelectionFocus::SplitPiece { split_id, .. } => {
                    render_split_strip(ui, inner_w, split_id, sk, toast_msg);
                }
                SketchSelectionFocus::None => {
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
    let mut pin_t = sk.data.point_pins.get(&pi).map(|p| p.t).unwrap_or(0.5);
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
        if is_pinned {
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
        } else {
            let delta = next_pos - Vec3::from_array(old_arr);
            let sel_pts = sk.selected_points.clone();
            for s_idx in sel_pts {
                if !sk.data.is_point_pinned(s_idx)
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
        if let Some(pin) = sk.data.point_pins.get_mut(&pi) {
            pin.t = pin_t.clamp(0.0, 1.0);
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
        SelectedPointSplineContext::Chain(cid, pi) => sk
            .data
            .chains
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.handle_mode_for(pi))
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
                    SelectedPointSplineContext::Chain(cid, pi) => {
                        if sel_pts.is_empty() {
                            sk.data.set_chain_point_handle_mode(cid, pi, mode);
                        } else {
                            for s_pi in sel_pts {
                                sk.data.set_chain_point_handle_mode(cid, s_pi, mode);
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
            if ShredderPillButton::new("Ungroup")
                .accent(ShredderAccent::Red)
                .height(20.0)
                .show(ui)
                .clicked()
                && sk.data.ungroup_blend(bid)
            {
                sk.selection_focus = SketchSelectionFocus::None;
                *toast_msg = Some(("Blend removed (points kept)".to_owned(), ShredderAccent::Blue));
            }
        });
    });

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
            .speed(0.1)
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
            .speed(0.1)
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
}

fn render_trim_strip(
    ui: &mut egui::Ui,
    inner_w: f32,
    tid: u64,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    let Some(tr_snap) = sk.data.trims.iter().find(|t| t.id == tid).cloned() else {
        sk.selection_focus = SketchSelectionFocus::None;
        return;
    };
    ui.label(
        egui::RichText::new("TRIM SPAN")
            .font(text_font(10.5))
            .strong()
            .color(pal.text_muted),
    );
    let half_w = ((inner_w - 6.0) * 0.5).floor().max(54.0);
    let mut ta = sk
        .data
        .point_pins
        .get(&tr_snap.pt_a)
        .map(|p| p.t)
        .unwrap_or(0.25);
    let mut tb = sk
        .data
        .point_pins
        .get(&tr_snap.pt_b)
        .map(|p| p.t)
        .unwrap_or(0.75);
    let mut t_changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        t_changed |= ShredderNumberField::new(&mut ta)
            .prefix("t1 ")
            .unit("")
            .range(0.0, 1.0)
            .speed(0.005)
            .decimals(3)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed();
        t_changed |= ShredderNumberField::new(&mut tb)
            .prefix("t2 ")
            .unit("")
            .range(0.0, 1.0)
            .speed(0.005)
            .decimals(3)
            .width(half_w)
            .height(26.0)
            .show(ui)
            .changed();
    });
    if t_changed {
        if let Some(pa) = sk.data.point_pins.get_mut(&tr_snap.pt_a) {
            pa.t = ta.clamp(0.0, 1.0);
        }
        if let Some(pb) = sk.data.point_pins.get_mut(&tr_snap.pt_b) {
            pb.t = tb.clamp(0.0, 1.0);
        }
        sk.data.sync_pinned_points(Vec3::Z);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ShredderPillButton::new("Keep Inside")
            .accent(ShredderAccent::Blue)
            .selected(tr_snap.keep_inside)
            .height(24.0)
            .show(ui)
            .clicked()
            && let Some(tr) = sk.data.trims.iter_mut().find(|t| t.id == tid)
        {
            tr.keep_inside = !tr.keep_inside;
        }
        if ShredderPillButton::new("Restore Edge")
            .accent(ShredderAccent::Red)
            .height(24.0)
            .show(ui)
            .clicked()
            && sk.data.ungroup_trim(tid)
        {
            sk.selection_focus = SketchSelectionFocus::None;
            *toast_msg = Some(("Edge restored".to_owned(), ShredderAccent::Blue));
        }
    });
}

fn render_split_strip(
    ui: &mut egui::Ui,
    _inner_w: f32,
    sid: u64,
    sk: &mut SketchDraftSession,
    toast_msg: &mut Option<(String, ShredderAccent)>,
) {
    let pal = active_palette(ui.ctx());
    let Some(sp_snap) = sk.data.splits.iter().find(|s| s.id == sid).cloned() else {
        sk.selection_focus = SketchSelectionFocus::None;
        return;
    };
    let n_pcs = sp_snap.split_points.len() + 1;
    ui.label(
        egui::RichText::new(format!("SPLIT CURVE · {n_pcs} PIECES"))
            .font(text_font(10.5))
            .strong()
            .color(pal.text_muted),
    );
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
        for p_idx in 0..n_pcs {
            let is_hidden = sp_snap.hidden_pieces.contains(&p_idx);
            if ShredderPillButton::new(&format!("Pc {}", p_idx + 1))
                .accent(ShredderAccent::Blue)
                .selected(!is_hidden)
                .height(24.0)
                .show(ui)
                .clicked()
                && let Some(sp) = sk.data.splits.iter_mut().find(|s| s.id == sid)
            {
                if is_hidden {
                    sp.hidden_pieces.remove(&p_idx);
                } else {
                    sp.hidden_pieces.insert(p_idx);
                }
            }
        }
        if let Some(EdgeTargetRef::Segment(host_gid)) = sp_snap.host
            && ShredderPillButton::new("Edit Host")
                .accent(ShredderAccent::Blue)
                .height(24.0)
                .show(ui)
                .clicked()
        {
            sk.select_group(host_gid, false);
        }
        if ShredderPillButton::new("Ungroup")
            .accent(ShredderAccent::Red)
            .height(24.0)
            .show(ui)
            .clicked()
            && sk.data.ungroup_split(sid)
        {
            sk.selected_split_pieces.retain(|&(id, _)| id != sid);
            sk.selection_focus = SketchSelectionFocus::None;
            *toast_msg = Some(("Split ungrouped".to_owned(), ShredderAccent::Blue));
        }
    });
}

fn render_plane_right_card(ctx: &egui::Context, right_rect: Rect, tool: &mut ActiveToolState) {
    if tool.plane_draft.is_none() {
        return;
    }

    let (confirmed, cancelled) = render_card_shell(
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

            let mut mode_idx = DatumPlaneAttachMode::ALL
                .iter()
                .position(|&m| m == pl.data.mode)
                .unwrap_or(0);
            let prev_idx = mode_idx;

            ui.allocate_ui_with_layout(
                vec2(content_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let drop_w = (content_w - 44.0).max(96.0);
                    ShredderDropdown::new(
                        "plane_attach_mode_drop",
                        &mut mode_idx,
                        DatumPlaneAttachMode::dropdown_labels(),
                    )
                    .width(drop_w)
                    .height(34.0)
                    .placement(DropdownPlacement::Below)
                    .show(ui);

                    ui.add_space(10.0);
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

            ui.add_space(4.0);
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

            let scroll_max_h = (ui.available_height() - 4.0).max(50.0);
            egui::ScrollArea::vertical()
                .id_salt("plane_card_scroll")
                .max_height(scroll_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let scroll_w = (content_w - 8.0).max(140.0);
                    ui.set_min_width(scroll_w);
                    ui.set_max_width(scroll_w);
                    ui.spacing_mut().item_spacing.y = 8.0;

                    ShredderTextField::new(&mut pl.name)
                        .placeholder("Plane Name")
                        .width(scroll_w)
                        .show(ui);

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("REFERENCES ({}/3)", pl.data.references.len()))
                                .font(text_font(11.0))
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !pl.data.references.is_empty()
                                && ShredderPillButton::new("Clear")
                                    .icon(icons::TRASH)
                                    .accent(ShredderAccent::Red)
                                    .height(24.0)
                                    .show(ui)
                                    .clicked()
                            {
                                pl.data.references.clear();
                            }
                        });
                    });

                    if pl.data.references.is_empty() {
                        ui.label(
                            egui::RichText::new("Use Eyedropper to pick 1-3 vertices, edges, or faces")
                                .font(text_font(11.0))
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
                                        .font(text_font(12.0))
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ShredderPillButton::new("x")
                                        .accent(ShredderAccent::Red)
                                        .height(24.0)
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
                    }

                    shredder_divider(ui);

                    ui.label(
                        egui::RichText::new("OFFSET & NORMAL")
                            .font(text_font(11.0))
                            .strong()
                            .color(pal.text_muted),
                    );
                    ShredderNumberField::new(&mut pl.data.offset_local[0])
                        .prefix("X")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.offset_local[1])
                        .prefix("Y")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.offset_local[2])
                        .prefix("Z")
                        .unit("m")
                        .speed(0.05)
                        .decimals(2)
                        .width(scroll_w)
                        .show(ui);

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Flip Normal")
                                .font(text_font(12.5))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ShredderSwitch::new(&mut pl.data.flip_normal)
                                .size(22.0)
                                .show(ui);
                        });
                    });

                    shredder_divider(ui);

                    ui.label(
                        egui::RichText::new("TILT & EXTENT")
                            .font(text_font(11.0))
                            .strong()
                            .color(pal.text_muted),
                    );
                    ShredderNumberField::new(&mut pl.data.rotation_deg[0])
                        .prefix("Roll")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.rotation_deg[1])
                        .prefix("Pitch")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.rotation_deg[2])
                        .prefix("Yaw")
                        .unit("°")
                        .range(-360.0, 360.0)
                        .speed(0.5)
                        .decimals(1)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.size[0])
                        .prefix("Width")
                        .unit("m")
                        .range(0.25, 200.0)
                        .speed(0.1)
                        .decimals(2)
                        .width(scroll_w)
                        .show(ui);
                    ShredderNumberField::new(&mut pl.data.size[1])
                        .prefix("Height")
                        .unit("m")
                        .range(0.25, 200.0)
                        .speed(0.1)
                        .decimals(2)
                        .width(scroll_w)
                        .show(ui);
                });
        },
    );

    if confirmed {
        tool.confirm_plane_requested = true;
    } else if cancelled {
        tool.cancel_plane_requested = true;
    }
}

/// Paints 2D viewport HUD overlays: marquee box select, snap priority pill, and modal G/S/R readout.
pub fn render_viewport_tool_overlays(
    ctx: &egui::Context,
    tool: &ActiveToolState,
    bottom_bar_top_y: Option<f32>,
) {
    let pal = active_palette(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        Id::new("shredder_viewport_tool_overlays"),
    ));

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
                SnapKind::Edge | SnapKind::Surface => pal.accent_primary,
                SnapKind::Axis(AxisDir::X) => Color32::from_rgb(0xD9, 0x48, 0x48),
                SnapKind::Axis(AxisDir::Y) => pal.accent_green,
                SnapKind::Axis(AxisDir::Z) => pal.accent_primary,
                SnapKind::Plane => pal.surface,
            }
        };
        painter.rect_filled(pill_rect, CornerRadius::from(metrics::pill_radius(22.0)), col);
        painter.galley(pill_pos + vec2(8.0, 4.0), galley, Color32::WHITE);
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

        // 1. Observe mode -> bottom bar empty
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
            },
        );
        out_obs.textures_delta.clear();
        assert!(out_obs.shapes.is_empty());

        // 2. Sketch Mode -> bottom bar has Select/Draw/Plane, Sketch Right Card fits inside right_rect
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
                    render_viewport_tool_overlays(ui.ctx(), &tool, Some(bottom_rect.top()));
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

        // 5. Datum Plane Right Card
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
    }
}
