//! Bigger jobs for the drive Windows is on.

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, widgets as w};
use crate::care::{DriveCare, Job};
use crate::format;
use crate::system::Vitals;

#[derive(Default)]
pub struct Care {
    busy: Option<Job>,
    status: String,
}

impl App {
    /// Looks up the things that hardly ever change. The Overview uses them too.
    pub(super) fn load_checkup(&mut self) {
        let check = self.pc.check;
        self.spawn(check, |app, checkup| app.checkup = Some(checkup));
    }

    fn start_job(&mut self, job: Job) {
        if self.care.busy.is_some() {
            return;
        }
        let status = match job {
            Job::Optimize => "Optimizing the drive. You can keep using the PC.",
            Job::RemoveOldUpdates => "Removing replaced updates. This can take 10 minutes or more, and you can keep using the PC.",
            Job::HibernationOff => "Turning hibernation off...",
            Job::HibernationOn => "Turning hibernation on...",
            Job::SchedulingOn | Job::SchedulingOff | Job::RestartSound | Job::RestartBluetooth => return, // these belong to the Gaming page
        };
        self.care.busy = Some(job);
        self.care.status = status.into();
        let (care, check) = (self.pc.care, self.pc.check);
        let before = self.vitals.as_ref().map_or(0, |v| v.disk_free);
        self.spawn(move || (care(job), check()), move |app, (done, now)| {
            let old = app.checkup.replace(now).unwrap_or_default().drive;
            app.care.busy = None;
            let is_done = done == Ok(true);
            app.care.status = match (done, job) {
                (Err(why), _) => format!("That did not work. {why}"),
                (Ok(false), _) => "Nothing was changed, because Windows did not get permission.".into(),
                (Ok(true), Job::Optimize) => format!("Drive {} is optimized.", old.drive),
                (Ok(true), Job::HibernationOff) => format!("Hibernation is off. That freed {}.", format::size(old.hibernation)),
                (Ok(true), Job::HibernationOn) => "Hibernation is on.".into(),
                (Ok(true), Job::RemoveOldUpdates) => "Replaced updates are gone.".into(),
                (Ok(true), _) => String::new(),
            };
            app.sample_then(move |app| {
                if !is_done || job != Job::RemoveOldUpdates {
                    return;
                }
                // Other programs use the drive too, so this is only roughly what the job freed.
                let freed = app.vitals.as_ref().map_or(0, |v| v.disk_free).saturating_sub(before);
                app.care.status = if freed < 50 << 20 {
                    "Done. There was little left to remove.".into()
                } else {
                    format!("Replaced updates are gone. That freed about {}.", format::size(freed))
                };
            });
        });
    }

    fn ask_for_job(&mut self, job: Job, drive: &DriveCare) {
        let (title, text, yes) = match job {
            Job::Optimize | Job::HibernationOn | Job::SchedulingOn | Job::SchedulingOff | Job::RestartSound | Job::RestartBluetooth => return self.start_job(job),
            Job::RemoveOldUpdates => (
                "Remove replaced Windows updates?",
                "Windows deletes the old versions of files that its updates have replaced. Your own files are not touched.\n\nThis can't be undone, and can take 10 minutes or more.".to_owned(),
                "Remove them",
            ),
            Job::HibernationOff => {
                let battery = if drive.has_battery {
                    " If the battery runs out while this PC sleeps, unsaved work is lost."
                } else {
                    ""
                };
                let text = format!(
                    "This frees {}. Hibernate disappears from the power menu, and Windows starts a little slower after Shut down.{battery}\n\nYou can turn it back on here.",
                    format::size(drive.hibernation)
                );
                ("Turn off hibernation?", text, "Turn it off")
            }
        };
        self.ask(title, text, yes, "Cancel", move |app, agreed| {
            if agreed {
                app.start_job(job);
            }
        });
    }

    pub(super) fn show_care(&mut self, ui: &mut Ui) {
        let drive = self.checkup.as_ref().map(|c| c.drive.clone());
        let (mut chosen, mut open_storage) = (None, false);
        w::scroll(ui, "care", |ui| {
            let permission = if self.elevated { "" } else { " Windows asks for permission before each one." };
            let share = |bytes: u64| self.vitals.as_ref().map_or(0.0, |v| (bytes as f64 / v.disk_total.max(1) as f64) as f32);
            let used = self.vitals.as_ref().map_or(0, |v| v.disk_total.saturating_sub(v.disk_free));
            let sleeps = drive.as_ref().map_or(0, |d| d.hibernation.min(used));
            self.scene.show_stage(ui, &Stage {
                title: "Drive care",
                lead: &format!("Bigger jobs, done by Windows' own tools.{permission}"),
                news: &self.care.status,
                picture: Picture::new(Subject::Disc).shares(share(used), share(sleeps)).busy(self.care.busy.is_some()),
                margin: 0.0,
            }, |_| None);
            let Some(drive) = &drive else { return };
            if let Some(v) = self.vitals.as_ref().filter(|v| v.disk_total > 0) {
                show_space(ui, v, drive);
                ui.add_space(16.0);
            }
            let busy = self.care.busy;
            let action = |job: Job, text: &'static str| w::Button::new(if busy == Some(job) { "Working..." } else { text }).enabled(busy.is_none());
            w::list(ui, |ui| {
                let last = drive.optimized.as_ref().map(|date| format!(" Last done on {date}.")).unwrap_or_default();
                let detail = match drive.solid_state {
                    Some(true) => "Tells the solid-state drive which space is free again, so writing stays fast. Takes a minute or two.",
                    Some(false) => "Puts the pieces of files back together, so the hard disk reads them faster. Can take an hour or more.",
                    None => "Does what suits the drive. Can take a while.",
                };
                let detail = format!("{detail} Windows also does this by itself now and then.{last}");
                if w::action_row(ui, true, "\u{EDA2}", &format!("Optimize drive {}", drive.drive), &detail, action(Job::Optimize, "Optimize now")) {
                    chosen = Some(Job::Optimize);
                }

                let detail = "Windows keeps the old version of files that an update replaced for a month or more. This removes them now, and often frees a few GB.";
                if w::action_row(ui, false, "\u{E777}", "Replaced Windows updates", detail, action(Job::RemoveOldUpdates, "Remove them")) {
                    chosen = Some(Job::RemoveOldUpdates);
                }

                if drive.can_hibernate || drive.hibernation > 0 {
                    let on = drive.hibernation > 0;
                    let detail = if on {
                        format!(
                            "Keeps {} of {} ready to store what is in memory, for Hibernate and a faster start after Shut down. Turn off to get that space back.",
                            format::size(drive.hibernation), drive.drive
                        )
                    } else {
                        "Turn on for Hibernate and a faster start after Shut down. It takes a few GB of the drive, depending on how much memory the PC has.".into()
                    };
                    if w::switch_row(ui, false, "\u{E708}", "Hibernation", &detail, on, busy.is_none()) {
                        chosen = Some(if on { Job::HibernationOff } else { Job::HibernationOn });
                    }
                }

                if drive.old_windows {
                    let detail = "The version from before the last upgrade is still here, and is often larger than 10 GB. Remove it in Windows settings once everything works.";
                    open_storage = w::action_row(ui, false, "\u{E81C}", "Previous Windows version", detail, w::Button::new("Open Storage settings"));
                }
            });
            ui.add_space(24.0);
        });
        if let (Some(job), Some(drive)) = (chosen, &drive) {
            self.ask_for_job(job, drive);
        }
        if open_storage {
            self.open("ms-settings:storagesense", "");
        }
    }
}

/// The drive as rows of dots. Lime is what turning hibernation off gives back.
fn show_space(ui: &mut Ui, v: &Vitals, drive: &DriveCare) {
    let area = w::block(ui, 118.0);
    w::board(ui, area, "space", |ui| {
        let t = theme(ui);
        let inner = area.shrink2(vec2(20.0, 16.0));
        let free = w::one_line(ui, &format!("{} free on {}", format::size(v.disk_free), v.disk_name), w::TOTAL, t.ink, inner.width() * 0.6);
        let free = w::put(ui, Align2::LEFT_TOP, inner.min, free);
        let kind = match drive.solid_state {
            Some(true) => "Solid-state drive",
            Some(false) => "Hard disk",
            None => "Drive",
        };
        let kind = w::one_line(ui, &format!("{kind}, {}", format::size(v.disk_total)), w::SMALL, t.muted, inner.width() * 0.4);
        w::put(ui, Align2::RIGHT_CENTER, pos2(inner.right(), free.rect.center().y), kind);

        let used = v.disk_total.saturating_sub(v.disk_free);
        let sleeps = drive.hibernation.min(used);
        let share = |bytes: u64| (bytes as f64 / v.disk_total as f64) as f32;
        let turn = share(used - sleeps);
        let gauge = Rect::from_min_size(pos2(inner.left(), free.rect.bottom() + 10.0), vec2(inner.width(), 20.0));
        w::dots(ui, gauge, &[(0.0, turn, t.data), (turn, share(used), t.accent)]);
        let mut key = vec![(t.data, format!("{} in use", format::size(used - sleeps)))];
        if sleeps > 0 {
            key.push((t.accent, format!("{} for hibernation", format::size(sleeps))));
        }
        w::key(ui, pos2(inner.left(), inner.bottom() - 7.0), inner.width(), &key);
    });
}
