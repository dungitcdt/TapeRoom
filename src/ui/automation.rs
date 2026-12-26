//! Lanes below a track that show how its volume, pan and effects change.

use super::App;
use super::theme::{Theme, digits, hair};
use super::timeline::Tool;
use super::widgets::*;
use crate::fx;
use crate::i18n::{tr, trf};
use crate::model::*;
use crate::session::Plugin;
use eframe::egui::*;

/// How far from a point the pointer still takes hold of it.
const REACH: f32 = 8.0;

impl App {
    /// Shows or hides the lanes of a track. The first one moves the volume.
    pub fn toggle_lanes(&mut self, id: u64) {
        let Some(t) = self.session.project.track_mut(id) else { return };
        t.show_lanes = !t.show_lanes;
        if t.show_lanes && t.lanes.is_empty() {
            self.add_lane(id, Target::Volume, String::new());
        }
    }

    pub fn add_lane(&mut self, track: u64, target: Target, name: String) {
        let id = self.session.project.new_id();
        let Some(t) = self.session.project.track_mut(track) else { return };
        t.show_lanes = true;
        if !t.lanes.iter().any(|l| l.target == target) {
            t.lanes.push(Lane { id, target, name, points: vec![], on: true, write: false });
        }
    }

    /// Everything of a track that can change by itself.
    pub fn target_menu(&self, ui: &mut Ui, track: &Track) -> Option<(Target, String)> {
        let mut chosen = None;
        for (target, name) in [(Target::Volume, tr("Volume")), (Target::Pan, tr("Pan"))] {
            if ui.button(name).clicked() {
                chosen = Some((target, String::new()));
            }
        }
        for slot in &track.plugins {
            ui.menu_button(&slot.name, |ui| {
                let list: Vec<(u32, String)> = match (fx::Kind::from_id(&slot.cid), self.session.plugins.get(&slot.uid)) {
                    (Some(kind), _) => kind.params().iter().enumerate().map(|(i, p)| (i as u32, p.name.to_string())).collect(),
                    (None, Some(Plugin { live: Ok(v), .. })) => v.params(),
                    _ => vec![],
                };
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (id, name) in list {
                        if ui.button(&name).clicked() {
                            chosen = Some((Target::Param { uid: slot.uid, id }, format!("{}: {name}", slot.name)));
                        }
                    }
                });
            });
        }
        chosen
    }

    pub fn lanes(&mut self, ui: &mut Ui, theme: &Theme, id: u64, area: Rect, lanes: Rect, below: Rect) {
        let Some(track) = self.session.project.track_mut(id).cloned() else { return };
        let color = theme.track(track.color);
        let height = area.height() / track.lanes.len() as f32;
        let now = self.session.position();
        let (mut edited, mut remove, mut add) = (None, None, None);
        for (i, lane) in track.lanes.iter().enumerate() {
            let row = Rect::from_min_size(area.min + vec2(0.0, i as f32 * height), vec2(area.width(), height));
            if !row.intersects(below) {
                continue;
            }
            let mut new = lane.clone();
            let still = self.session.place(&track, lane.target);
            let body = row.with_min_x(lanes.left());
            theme.fill(&ui.painter().with_clip_rect(lanes), body, 0, mix(*theme.lane, *theme.background, 0.35), false);
            self.grid(&ui.painter().with_clip_rect(lanes), theme, body, lanes);
            self.curve(ui, theme, &track, &mut new, body, lanes, still, color);

            let head = row.with_max_x(lanes.left() - 1.0);
            let clip = head.intersect(below);
            let p = ui.painter().with_clip_rect(clip);
            theme.fill(&p, head, 0, mix(*theme.header, *theme.background, 0.35), true);
            p.rect_filled(head.with_max_x(head.left() + 4.0), 0, color);
            p.hline(head.x_range(), head.bottom() - 0.5, hair(theme.outline.gamma_multiply(0.6)));
            let mut ui = super::timeline::child(ui, ("lane head", lane.id), head.with_min_x(head.left() + 24.0).shrink2(vec2(4.0, 4.0)), clip);
            ui.spacing_mut().item_spacing = vec2(3.0, 2.0);
            let shown = if lane.on && !lane.write { lane.at(now).unwrap_or(still) } else { still };
            ui.horizontal(|ui| {
                let width = ui.available_width() - 48.0;
                let picked = dropdown(ui, theme, &lane_name(lane), width, tr("What this lane moves"), |ui| self.target_menu(ui, &track));
                if let Some((target, name)) = picked.flatten() {
                    // Points drawn for one thing would mean something else for another.
                    if lane.points.is_empty() {
                        (new.target, new.name) = (target, name);
                    } else {
                        add = Some((target, name));
                    }
                }
                let text = self.place_text(&track, lane.target, shown);
                ui.add_sized(vec2(44.0, 16.0), Label::new(RichText::new(text).font(digits(9.5)).color(*theme.text_dim)).truncate());
            });
            ui.horizontal(|ui| {
                let size = vec2(20.0, 16.0);
                if tool_button(ui, theme, Glyph::Font(icon::POWER), lane.on.then_some(*theme.accent), size, tr("Follow this lane")).clicked() {
                    new.on = !new.on;
                }
                letter_toggle(ui, theme, "W", &mut new.write, *theme.record, tr("Write: while the music plays, moving the control draws the lane"));
                if tool_button(ui, theme, Glyph::Font(icon::ERASE), None, size, tr("Remove all points")).clicked() {
                    new.points.clear();
                }
                if tool_button(ui, theme, Glyph::Font(icon::CLOSE), None, size, tr("Remove this lane")).clicked() {
                    remove = Some(i);
                }
                if i + 1 == track.lanes.len() {
                    let r = tool_button(ui, theme, Glyph::Font(icon::ADD), None, size, tr("Add a lane"));
                    Popup::menu(&r).show(|ui| add = self.target_menu(ui, &track).or(add.take()));
                }
            });
            if new != *lane || new.write != lane.write {
                edited = Some((i, new));
            }
        }
        let Some(t) = self.session.project.track_mut(id) else { return };
        if let Some((i, lane)) = edited {
            t.lanes[i] = lane;
        }
        if let Some(i) = remove {
            t.lanes.remove(i);
            t.show_lanes = !t.lanes.is_empty();
        }
        if let Some((target, name)) = add {
            self.add_lane(id, target, name);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn curve(&mut self, ui: &mut Ui, theme: &Theme, track: &Track, lane: &mut Lane, body: Rect, lanes: Rect, still: f32, color: Color32) {
        let seen = body.intersect(lanes);
        if !seen.is_positive() {
            return;
        }
        let range = body.shrink2(vec2(0.0, 5.0));
        let y = |v: f32| range.bottom() - v * range.height();
        let r = ui.interact(seen, ui.scope_id().with(("curve", lane.id)), Sense::click_and_drag());
        let at = |i: &Point| pos2(self.view.x(lanes, i.time), y(i.value));
        let near = |lane: &Lane, p: Pos2| {
            let far = |i: &usize| at(&lane.points[*i]).distance(p);
            (0..lane.points.len()).filter(|i| far(i) < REACH).min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        let erasing = self.view.tool == Tool::Erase;
        let free = ui.input(|i| i.modifiers.alt);
        let place = |p: Pos2| Point {
            time: self.view.snapped(self.view.time(lanes, p.x), &self.session.project, free).max(0.0),
            value: ((range.bottom() - p.y) / range.height()).clamp(0.0, 1.0),
        };
        let insert = |lane: &mut Lane, new: Point| {
            let i = lane.points.partition_point(|p| p.time < new.time);
            if lane.points.get(i).is_some_and(|p| (p.time - new.time).abs() < 1e-9) {
                lane.points[i] = new;
            } else {
                lane.points.insert(i, new);
            }
            i
        };
        let held = r.id.with("held");
        let press = ui.input(|i| i.pointer.press_origin());
        if r.drag_started_by(PointerButton::Primary) && !erasing && let Some(from) = press {
            let i = near(lane, from).unwrap_or_else(|| insert(lane, place(from)));
            ui.data_mut(|d| d.insert_temp(held, i));
        }
        let mut grabbed = None;
        if r.dragged_by(PointerButton::Primary) && !erasing
            && let Some(i) = ui.data(|d| d.get_temp::<usize>(held)).filter(|i| *i < lane.points.len())
            && let Some(p) = r.interact_pointer_pos()
        {
            let mut to = place(p);
            // Points keep their order.
            let low = i.checked_sub(1).map_or(0.0, |i| lane.points[i].time + 0.001);
            let high = lane.points.get(i + 1).map_or(f64::MAX, |p| p.time - 0.001);
            to.time = to.time.max(low).min(high);
            if ui.input(|i| i.modifiers.shift) {
                to.time = lane.points[i].time;
            }
            lane.points[i] = to;
            grabbed = Some(i);
        }
        let pointer = r.interact_pointer_pos().or(r.hover_pos());
        let over = pointer.and_then(|p| near(lane, p));
        if (r.secondary_clicked() || erasing && r.clicked()) && let Some(i) = over {
            lane.points.remove(i);
        } else if r.clicked() && !erasing && over.is_none() && let Some(p) = pointer {
            insert(lane, place(p));
        }

        let p = ui.painter().with_clip_rect(lanes);
        let lit = lane.on && !lane.points.is_empty();
        let ink = if !lit { *theme.text_dim } else if theme.dark { mix(color, Color32::WHITE, 0.35) } else { mix(color, Color32::BLACK, 0.25) };
        // With no points the value stays where the control is.
        let first = lane.points.first().map_or(still, |p| p.value);
        let last = lane.points.last().map_or(still, |p| p.value);
        let mut line = vec![pos2(lanes.left(), y(first))];
        line.extend(lane.points.iter().map(at));
        line.push(pos2(lanes.right().max(line.last().unwrap().x), y(last)));
        line.retain(|p| p.x >= lanes.left() - 1e5 && p.x <= lanes.right() + 1e5);
        if lane.points.is_empty() {
            p.extend(Shape::dashed_line(&line, Stroke::new(1.0, ink), 5.0, 4.0));
        } else {
            for pair in line.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if b.x >= lanes.left() && a.x <= lanes.right() && b.x >= a.x {
                    p.add(Shape::convex_polygon(vec![a, b, pos2(b.x, range.bottom()), pos2(a.x, range.bottom())], ink.gamma_multiply(0.12), Stroke::NONE));
                }
            }
            p.add(Shape::line(line, Stroke::new(1.5, ink)));
        }
        let over = grabbed.or(over).filter(|i| *i < lane.points.len());
        for (i, point) in lane.points.iter().enumerate() {
            let c = at(point);
            if lanes.x_range().expand(6.0).contains(c.x) {
                let hot = over == Some(i);
                p.circle(c, if hot { 5.0 } else { 3.5 }, if hot { *theme.text } else { ink }, Stroke::new(1.0, *theme.background));
            }
        }
        if let Some(i) = over {
            let point = lane.points[i];
            let text = self.place_text(track, lane.target, point.value);
            let c = at(&point);
            let galley = p.layout_no_wrap(text, digits(10.0), *theme.text);
            let mut tag = Rect::from_min_size(c + vec2(9.0, -galley.size().y - 5.0), galley.size()).expand2(vec2(4.0, 2.0));
            tag = tag.translate(vec2(0.0, (body.top() + 1.0 - tag.top()).max(0.0)));
            p.rect_filled(tag, 3, *theme.panel);
            p.galley(tag.min + vec2(4.0, 2.0), galley, *theme.text);
            ui.set_cursor_icon(CursorIcon::Grab);
        } else if r.hovered() {
            ui.set_cursor_icon(if erasing { CursorIcon::Default } else { CursorIcon::Crosshair });
        }
        r.on_hover_text_at_pointer(tr("Click to add a point, drag to move it, right-click to remove it."));
    }

    fn place_text(&self, track: &Track, target: Target, place: f32) -> String {
        match target {
            Target::Volume => db_text(volume_at(place)),
            Target::Pan => pan_text(place * 2.0 - 1.0),
            Target::Param { uid, id } => {
                let kind = track.plugins.iter().find(|s| s.uid == uid).and_then(|s| fx::Kind::from_id(&s.cid));
                match kind.and_then(|k| k.params().get(id as usize)) {
                    Some(p) => super::effects::value_text(p, p.at(place)),
                    None => format!("{:.0} %", place * 100.0),
                }
            }
        }
    }
}

fn lane_name(lane: &Lane) -> String {
    match lane.target {
        Target::Volume => tr("Volume").into(),
        Target::Pan => tr("Pan").into(),
        Target::Param { .. } => lane.name.clone(),
    }
}

/// The button on a track that shows its lanes.
pub fn lanes_tip(track: &Track) -> String {
    trf("Automation ({})", &[&track.lanes.len()])
}
