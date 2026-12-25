//! Bigger jobs for the drive Windows is on.

use egui::Ui;

use super::theme::theme;
use super::{App, widgets as w};
use crate::care::{DriveCare, Job};
use crate::format;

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
        self.care.busy = Some(job);
        self.care.status = match job {
            Job::Optimize => "Optimizing the drive. You can keep using the PC.",
            Job::RemoveOldUpdates => "Removing replaced updates. This can take 10 minutes or more, and you can keep using the PC.",
            Job::HibernationOff => "Turning hibernation off...",
            Job::HibernationOn => "Turning hibernation on...",
        }.into();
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
            Job::Optimize | Job::HibernationOn => return self.start_job(job),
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
        let t = theme(ui);
        let drive = self.checkup.as_ref().map(|c| c.drive.clone());
        let (mut chosen, mut open_storage) = (None, false);
        w::scroll(ui, "care", |ui| {
            ui.add_space(4.0);
            let permission = if self.elevated { "" } else { " Windows asks for permission before each one." };
            w::page_head(ui, "Drive care", &format!("Bigger jobs, done by Windows' own tools.{permission}"));
            w::status(ui, &self.care.status, w::STRONG, t.ink, 14.0, 0.0);
            ui.add_space(20.0);
            let Some(drive) = &drive else { return };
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
                if w::action_row(ui, true, &format!("Optimize drive {}", drive.drive), &detail, action(Job::Optimize, "Optimize now")) {
                    chosen = Some(Job::Optimize);
                }

                let detail = "Windows keeps the old version of files that an update replaced for a month or more. This removes them now, and often frees a few GB.";
                if w::action_row(ui, false, "Replaced Windows updates", detail, action(Job::RemoveOldUpdates, "Remove them")) {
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
                    if w::switch_row(ui, false, "Hibernation", &detail, on, busy.is_none()) {
                        chosen = Some(if on { Job::HibernationOff } else { Job::HibernationOn });
                    }
                }

                if drive.old_windows {
                    let detail = "The version from before the last upgrade is still here, and is often larger than 10 GB. Remove it in Windows settings once everything works.";
                    open_storage = w::action_row(ui, false, "Previous Windows version", detail, w::Button::new("Open Storage settings"));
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
