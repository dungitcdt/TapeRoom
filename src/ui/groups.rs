//! Groups of tracks: a header above their first track that folds them away
//! and works on all of them at once.

use super::App;
use super::theme::{Theme, hair, icons};
use super::timeline::child;
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::model::*;
use eframe::egui::*;

pub const HEAD: f32 = 26.0;

impl App {
    pub fn group_head(&mut self, ui: &mut Ui, theme: &Theme, id: u64, row: Rect, lanes: Rect, below: Rect) {
        let members: Vec<Track> = self.session.project.tracks.iter().filter(|t| t.group == Some(id)).cloned().collect();
        let Some(group) = self.session.project.groups.iter_mut().find(|g| g.id == id) else { return };
        let color = theme.track(group.color);

        // On the right, everything the group holds at a glance.
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        theme.fill(&p, lane, 0, mix(*theme.lane, color, 0.10), false);
        let height = ((HEAD - 6.0) / members.len().max(1) as f32).min(8.0);
        for (i, t) in members.iter().enumerate() {
            let y = lane.top() + 3.0 + i as f32 * height;
            for c in &t.clips {
                let bar = Rect::from_x_y_ranges(self.view.x(lanes, c.start)..=self.view.x(lanes, c.end()), y..=y + (height - 1.0).max(1.0));
                if bar.intersects(lanes) {
                    p.rect_filled(bar, 1, theme.track(t.color).gamma_multiply(if c.muted || t.mute || group.mute { 0.25 } else { 0.75 }));
                }
            }
        }

        let head = row.with_max_x(lanes.left() - 1.0);
        let clip = head.intersect(below);
        let r = ui.interact(clip, ui.scope_id().with(("group", id)), Sense::click());
        let p = ui.painter().with_clip_rect(clip);
        theme.fill(&p, head, 0, mix(*theme.header, color, 0.22), true);
        p.hline(head.x_range(), head.bottom() + 0.5, hair(*theme.outline));
        let arrow = head.with_max_x(head.left() + 20.0);
        p.rect_filled(arrow, 0, color);
        let fold = ui.interact(arrow.intersect(clip), ui.scope_id().with(("fold group", id)), Sense::click());
        let tip = if group.folded { tr("Show the tracks") } else { tr("Hide the tracks") };
        fold.widget_info(|| WidgetInfo::selected(Role::Button, true, !group.folded, format!("{tip}: {}", group.name)));
        p.text(arrow.center(), Align2::CENTER_CENTER, if group.folded { icon::NEXT } else { icon::DOWN }, icons(8.0), ink_on(color));
        if fold.on_hover_text(tip).clicked() || r.double_clicked() {
            group.folded = !group.folded;
        }
        let mut arm = members.iter().all(|t| t.armed);
        let before = arm;
        let mut label = None;
        {
            let inner = Rect::from_min_max(pos2(arrow.right() + 7.0, head.top() + 4.0), pos2(head.right() - 6.0, head.bottom() - 4.0));
            let mut ui = child(ui, ("group", id), inner, clip);
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.horizontal_centered(|ui| {
                label = Some(name_label(ui, theme, &mut group.name, &mut self.view.rename, Place::Group, id, 74.0, 11.5));
                fader(ui, theme, &mut group.volume_db, vec2(inner.width() - 74.0 - 3.0 * 21.0 - 5.0, 17.0), &trf("{} volume", &[&group.name]));
                letter_toggle(ui, theme, "M", &mut group.mute, *theme.mute, tr("Mute the group"));
                letter_toggle(ui, theme, "S", &mut group.solo, *theme.solo, tr("Solo the group"));
                letter_toggle(ui, theme, "R", &mut arm, *theme.record, tr("Arm all tracks of the group"));
            });
        }
        let mut dissolve = false;
        for r in [r].into_iter().chain(label) {
            context(&r).show(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_space(MENU_PAD - 1.5);
                    for i in 0..theme.tracks.len() {
                        if swatch(ui, theme.track(i), group.color % theme.tracks.len() == i, trf("Colour {}", &[&(i + 1)])) {
                            group.color = i;
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(tr("Rename")).clicked() {
                    self.view.rename = Some(Rename::new(Place::Group, id, &group.name));
                }
                dissolve |= ui.button(tr("Ungroup")).clicked();
            });
        }
        for t in self.session.project.tracks.iter_mut().filter(|t| t.group == Some(id)) {
            if arm != before {
                t.armed = arm;
            }
            if dissolve {
                t.group = None;
            }
        }
    }

    /// The part of a track's menu about groups.
    pub fn group_menu(&mut self, ui: &mut Ui, id: u64) {
        let project = &mut self.session.project;
        let now = project.track_mut(id).and_then(|t| t.group);
        let mut to = now;
        for g in &project.groups {
            ui.selectable_value(&mut to, Some(g.id), &g.name);
        }
        if ui.button(tr("New group")).clicked() {
            to = Some(project.add_group());
        }
        if now.is_some() && ui.button(tr("Take out of the group")).clicked() {
            to = None;
        }
        if to != now {
            project.set_group(id, to);
            ui.close();
        }
    }
}
