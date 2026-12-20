//! Device Tools panel: remote devices, snapshots, location routes, foldable
//! postures, system-image filtering and the other device controls.
//!
//! Extracted verbatim from `gui.rs`; the shared colours and row helpers stay
//! there and are imported.

use eframe::egui;
use egui::RichText;

use crate::gui::{
    avd_list_text, banner_line, battery_outcome_text, deep_link_result_text, deploy_only_text,
    field_row, launch_plan_text, multi_outcome_text, recording_actions, remote_session_text,
    rotation_line, snapshot_result_color, snapshot_target_ready, split_install_text,
    wipe_outcome_text, ERROR, MUTED, RUN_GREEN, WARNING,
};
use crate::studio::{Banner, Studio};

/// Device Tools: remote devices, snapshots, location routes, foldable
/// postures and system-image filtering in one window.
pub(crate) fn device_tools_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.device_tools_open {
        return;
    }
    let mut close = false;
    let mut reserve = false;
    let mut release: Option<usize> = None;
    let mut sign_in = false;
    let mut sign_out = false;
    let mut snapshot_save = false;
    let mut snapshot_restore = false;
    let mut wipe = false;
    let mut record = false;
    let mut retry_save = false;
    let mut play = false;
    let mut apply_battery = false;
    let mut deploy_multi = false;
    let mut launch = false;
    let mut deliver = false;
    let mut install_only = false;
    let mut rename_avd = false;
    let mut install_splits: Option<Vec<String>> = None;
    let mut load_snapshots = false;
    let mut load_route = false;
    let mut start_replay = false;
    let mut stop_replay = false;
    let mut next_posture = false;
    let mut load_images = false;
    let mut rotate = false;
    let mut copy: Option<String> = None;
    egui::Window::new("Device Tools")
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("device-tools")
                .max_height(520.0)
                .show(ui, |ui| {
                    egui::CollapsingHeader::new(
                        RichText::new("Remote devices").strong().size(11.0),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        field_row(ui, "Provider", &mut studio.remote_provider, "firebase");
                        field_row(ui, "Model", &mut studio.remote_model, "Pixel 7");
                        field_row(ui, "Ticket", &mut studio.remote_ticket, "account ticket");
                        ui.horizontal(|ui| {
                            let signed_in = studio.remote_session.signed_in();
                            ui.label(
                                RichText::new(remote_session_text(
                                    signed_in,
                                    studio.remote_devices.len(),
                                ))
                                .size(10.5)
                                .color(if signed_in { RUN_GREEN } else { MUTED }),
                            );
                            if ui.button("Sign in").clicked() {
                                sign_in = true;
                            }
                            if ui.button("Sign out").clicked() {
                                sign_out = true;
                            }
                        });
                        if ui
                            .add_enabled(
                                !studio.remote_ticket.trim().is_empty(),
                                egui::Button::new("Reserve"),
                            )
                            .on_hover_text("Reserve a device; a ticket signs in first")
                            .clicked()
                        {
                            reserve = true;
                        }
                        for (index, device) in studio.remote_devices.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(crate::remotedevice::display(device))
                                        .monospace()
                                        .size(10.5),
                                );
                                if ui.small_button("Release").clicked() {
                                    release = Some(index);
                                }
                            });
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Snapshots").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(ui, "AVD", &mut studio.snapshot_avd, "Pixel_10a");
                        field_row(ui, "Snapshot", &mut studio.snapshot_name, "quickboot");
                        let target_ready = snapshot_target_ready(
                            studio.selected_device.as_deref(),
                            &studio.device_infos,
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(target_ready, egui::Button::new("Save snapshot"))
                                .clicked()
                            {
                                snapshot_save = true;
                            }
                            if ui
                                .add_enabled(target_ready, egui::Button::new("Restore snapshot"))
                                .clicked()
                            {
                                snapshot_restore = true;
                            }
                        });
                        if !target_ready {
                            ui.label(
                                RichText::new("Select an emulator to save or restore snapshots.")
                                    .size(9.5)
                                    .color(MUTED),
                            );
                        }
                        if let Some(result) = &studio.snapshot_result {
                            ui.label(
                                RichText::new(&result.message)
                                    .size(10.5)
                                    .color(snapshot_result_color(result.success)),
                            );
                        }
                        let caption = ui.label(
                            RichText::new("Paste `adb -s <serial> emu avd snapshot list` output:")
                                .size(10.0)
                                .color(MUTED),
                        );
                        ui.add(
                            egui::TextEdit::multiline(&mut studio.snapshot_output)
                                .desired_rows(4)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(caption.id);
                        if ui.button("Parse").clicked() {
                            load_snapshots = true;
                        }
                        for snapshot in &studio.snapshots {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(crate::emulatorsnapshot::display(snapshot))
                                        .monospace()
                                        .size(10.5),
                                );
                                if ui.small_button("Save cmd").clicked() {
                                    copy = Some(crate::emulatorsnapshot::save_command(
                                        "emulator-5554",
                                        &snapshot.name,
                                    ));
                                }
                                if ui.small_button("Restore cmd").clicked() {
                                    copy = Some(crate::emulatorsnapshot::restore_command(
                                        "emulator-5554",
                                        &snapshot.name,
                                    ));
                                }
                            });
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Location route").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        let caption = ui.label(
                            RichText::new("Paste a GPX or KML track:")
                                .size(10.0)
                                .color(MUTED),
                        );
                        ui.add(
                            egui::TextEdit::multiline(&mut studio.location_route_text)
                                .desired_rows(5)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(caption.id);
                        if ui.button("Replay plan").clicked() {
                            load_route = true;
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !studio.location_route_points.is_empty()
                                        && studio.location_replay.is_none(),
                                    egui::Button::new("Replay"),
                                )
                                .on_hover_text(
                                    "Send the fixes and verify the guest location",
                                )
                                .clicked()
                            {
                                start_replay = true;
                            }
                            if ui
                                .add_enabled(
                                    studio.location_replay.is_some(),
                                    egui::Button::new("Stop replay"),
                                )
                                .clicked()
                            {
                                stop_replay = true;
                            }
                            if let Some(step) = &studio.location_replay_step {
                                ui.label(
                                    RichText::new(location_step_text(step))
                                        .size(10.0)
                                        .color(MUTED),
                                );
                            }
                        });
                        if !studio.location_route_points.is_empty() {
                            let distance = crate::locationroute::total_distance(
                                &studio.location_route_points,
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} points, {distance:.0} m",
                                    studio.location_route_points.len()
                                ))
                                .size(10.5)
                                .color(MUTED),
                            );
                            let commands = crate::locationroute::replay_commands(
                                "emulator-5554",
                                &studio.location_route_points,
                                500,
                            );
                            if ui.small_button("Copy commands").clicked() {
                                copy = Some(commands.join("\n"));
                            }
                            for command in commands.iter().take(6) {
                                ui.label(
                                    RichText::new(command).monospace().size(10.0),
                                );
                            }
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Foldable posture").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&studio.posture_name).size(11.0));
                            if ui.button("Next posture").clicked() {
                                next_posture = true;
                            }
                        });
                        if let Some(posture) =
                            crate::foldableposture::by_name(&studio.posture_name)
                        {
                            ui.label(
                                RichText::new(crate::foldableposture::config_description(
                                    &posture,
                                ))
                                .size(10.5)
                                .color(MUTED),
                            );
                            let command = crate::foldableposture::apply_command(
                                "emulator-5554",
                                &posture,
                            );
                            ui.label(RichText::new(&command).monospace().size(10.0));
                            if ui.small_button("Copy command").clicked() {
                                copy = Some(command);
                            }
                        }
                        // The guest's confirmation (or the reason it refused)
                        // is the banner set by next_posture().
                        if let Some((message, color)) =
                            studio.banner.as_ref().and_then(banner_line)
                        {
                            ui.label(RichText::new(message).size(10.0).color(color));
                        }
                        ui.label(
                            RichText::new(format!("profile: {}", studio.snapshot_avd))
                                .size(9.5)
                                .color(MUTED),
                        );
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Launch activity").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(
                            ui,
                            "Activity",
                            &mut studio.launch_activity_name,
                            ".MainActivity",
                        );
                        let package = studio
                            .active_variant()
                            .map(|variant| variant.application_id.clone())
                            .unwrap_or_default();
                        match crate::launchactivity::validate_activity(
                            &studio.launch_activity_name,
                        ) {
                            Ok(()) if !package.is_empty() => {
                                let component = crate::launchactivity::component(
                                    &package,
                                    &studio.launch_activity_name,
                                );
                                let serial = studio
                                    .selected_device
                                    .clone()
                                    .unwrap_or_else(|| "emulator-5554".to_string());
                                let command =
                                    crate::launchactivity::am_start(&serial, &component, &[]);
                                ui.label(RichText::new(&command).monospace().size(10.0));
                                if ui.small_button("Copy am start").clicked() {
                                    copy = Some(command);
                                }
                            }
                            Ok(()) => {
                                ui.label(
                                    RichText::new("Sync the project to know the package.")
                                        .size(10.0)
                                        .color(MUTED),
                                );
                            }
                            Err(message) => {
                                ui.label(RichText::new(message).size(10.0).color(ERROR));
                            }
                        }
                        if ui
                            .add_enabled(
                                studio.selected_device.is_some(),
                                egui::Button::new("Launch"),
                            )
                            .on_hover_text("Resolve the activity in the manifest and start it")
                            .clicked()
                        {
                            launch = true;
                        }
                        if let Some(text) = launch_plan_text(studio.launch_plan.as_ref()) {
                            ui.label(RichText::new(text).size(10.0).color(RUN_GREEN));
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Deep link").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(ui, "URI", &mut studio.deep_link_uri, "myapp://host/path");
                        let uri = studio.deep_link_uri.clone();
                        match crate::deeplink::validate(&uri) {
                            Ok(()) => {
                                let serial = studio
                                    .selected_device
                                    .clone()
                                    .unwrap_or_else(|| "emulator-5554".to_string());
                                let command = crate::deeplink::am_command(&serial, &uri, None);
                                ui.label(RichText::new(&command).monospace().size(10.0));
                                if ui.small_button("Copy am start").clicked() {
                                    copy = Some(command);
                                }
                            }
                            Err(message) => {
                                ui.label(RichText::new(message).size(10.0).color(MUTED));
                            }
                        }
                        if ui
                            .add_enabled(
                                studio.selected_device.is_some(),
                                egui::Button::new("Deliver"),
                            )
                            .on_hover_text("Send the link and check which activity resumed")
                            .clicked()
                        {
                            deliver = true;
                        }
                        if let Some((message, handled)) = deep_link_result_text(
                            studio.deep_link_delivery.as_ref(),
                            studio.deep_link_check.as_ref(),
                        ) {
                            ui.label(
                                RichText::new(message)
                                    .size(10.0)
                                    .color(if handled { RUN_GREEN } else { ERROR }),
                            );
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Deploy only").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        let package = studio
                            .active_variant()
                            .map(|variant| variant.application_id.clone())
                            .unwrap_or_default();
                        if package.is_empty() {
                            ui.label(
                                RichText::new("Sync the project to know the package.")
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        } else {
                            let serial = studio
                                .selected_device
                                .clone()
                                .unwrap_or_else(|| "emulator-5554".to_string());
                            let variant = studio
                                .active_variant()
                                .map(|variant| variant.name.clone())
                                .unwrap_or_default();
                            let apk = format!(
                                "<module>/build/outputs/apk/{variant}/<module>-{variant}.apk"
                            );
                            let plan = crate::deployonly::plan(&serial, &apk, &package);
                            for step in &plan {
                                ui.label(RichText::new(step).monospace().size(10.0));
                            }
                            ui.label(
                                RichText::new(crate::deployonly::summary(&plan))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                            if ui.small_button("Copy plan").clicked() {
                                copy = Some(plan.join("\n"));
                            }
                            if ui
                                .add_enabled(
                                    studio.selected_device.is_some(),
                                    egui::Button::new("Install"),
                                )
                                .on_hover_text("Install the APK and leave the app stopped")
                                .clicked()
                            {
                                install_only = true;
                            }
                            if let Some(result) = &studio.deploy_only_result {
                                ui.label(
                                    RichText::new(deploy_only_text(result))
                                        .size(10.0)
                                        .color(RUN_GREEN),
                                );
                            }
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Split install").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(ui, "ABI", &mut studio.split_abi, "arm64-v8a");
                        field_row(ui, "Density", &mut studio.split_density, "xxhdpi");
                        field_row(ui, "Language", &mut studio.split_language, "en");
                        ui.label(
                            RichText::new("Paste output-metadata.json:")
                                .size(10.0)
                                .color(MUTED),
                        );
                        ui.add(
                            egui::TextEdit::multiline(&mut studio.split_metadata)
                                .desired_rows(3)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        );
                        let splits = crate::splitinstall::parse_metadata(&studio.split_metadata);
                        if !splits.is_empty() {
                            let selected = crate::splitinstall::select(
                                &splits,
                                &studio.split_abi,
                                &studio.split_density,
                                &studio.split_language,
                            );
                            let apks: Vec<String> =
                                selected.iter().map(|split| split.path.clone()).collect();
                            let serial = studio
                                .selected_device
                                .clone()
                                .unwrap_or_else(|| "emulator-5554".to_string());
                            let command = format!(
                                "adb {}",
                                crate::splitinstall::install_args(&serial, &apks).join(" ")
                            );
                            ui.label(RichText::new(&command).monospace().size(10.0));
                            ui.label(
                                RichText::new(crate::splitinstall::summary(&selected))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                            if ui.small_button("Copy install-multiple").clicked() {
                                copy = Some(command);
                            }
                            if ui
                                .add_enabled(
                                    !apks.is_empty() && studio.selected_device.is_some(),
                                    egui::Button::new(split_install_text(apks.len())),
                                )
                                .on_hover_text("Install the selected splits as one operation")
                                .clicked()
                            {
                                install_splits = Some(apks.clone());
                            }
                            if let Some((message, color)) =
                                studio.banner.as_ref().and_then(banner_line)
                            {
                                ui.label(RichText::new(message).size(9.5).color(color));
                            }
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Multiple devices").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        let serials: Vec<String> = studio
                            .devices
                            .iter()
                            .map(|device| device.serial.clone())
                            .collect();
                        if serials.is_empty() {
                            ui.label(
                                RichText::new("No connected devices.")
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "{} device(s), same APK for each:",
                                    serials.len()
                                ))
                                .size(10.5)
                                .color(MUTED),
                            );
                            for command in
                                crate::multidevice::install_commands(&serials, "<apk>")
                            {
                                ui.label(RichText::new(command).monospace().size(10.0));
                            }
                            if ui.button("Deploy").clicked() {
                                deploy_multi = true;
                            }
                            for outcome in &studio.multi_device_outcomes {
                                ui.label(
                                    RichText::new(multi_outcome_text(outcome))
                                        .monospace()
                                        .size(10.0)
                                        .color(if outcome.status == "failed" {
                                            ERROR
                                        } else {
                                            MUTED
                                        }),
                                );
                            }
                            if !studio.multi_device_outcomes.is_empty() {
                                ui.label(
                                    RichText::new(crate::multidevice::summary(
                                        &studio.multi_device_outcomes,
                                    ))
                                    .size(10.0)
                                    .color(MUTED),
                                );
                            }
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Before-launch tasks").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        let tasks = crate::prelaunch::default_tasks();
                        ui.label(
                            RichText::new(crate::prelaunch::summary(&tasks)).size(10.5),
                        );
                        for task in &tasks {
                            ui.label(RichText::new(&task.name).monospace().size(10.0));
                        }
                        ui.label(
                            RichText::new("A failed task blocks deployment.")
                                .size(9.5)
                                .color(MUTED),
                        );
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Screen rotation").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&studio.rotation_name).size(11.0));
                            if ui
                                .button("Apply rotation")
                                .on_hover_text("Rotate the guest and verify it accepted")
                                .clicked()
                            {
                                rotate = true;
                            }
                        });
                        let (rotation_text, rotation_ok) = rotation_line(
                            &studio.rotation_name,
                            studio.rotation_error.as_deref(),
                        );
                        ui.label(
                            RichText::new(rotation_text)
                                .size(9.5)
                                .color(if rotation_ok { MUTED } else { ERROR }),
                        );
                        let rotation = match studio.rotation_name.as_str() {
                            "Portrait" => crate::devicerotate::Rotation::Portrait,
                            "Landscape" => crate::devicerotate::Rotation::Landscape,
                            "ReversePortrait" => crate::devicerotate::Rotation::ReversePortrait,
                            _ => crate::devicerotate::Rotation::ReverseLandscape,
                        };
                        let serial = studio
                            .selected_device
                            .clone()
                            .unwrap_or_else(|| "emulator-5554".to_string());
                        let command = crate::devicerotate::command(&serial, rotation);
                        ui.label(RichText::new(&command).monospace().size(10.0));
                        if ui.small_button("Copy rotate").clicked() {
                            copy = Some(command);
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Battery").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        ui.add(
                            egui::Slider::new(&mut studio.battery_level, 0..=100).text("level"),
                        );
                        ui.label(
                            RichText::new(crate::batterycontrol::level_bar(
                                studio.battery_level,
                                12,
                            ))
                            .monospace()
                            .size(10.5),
                        );
                        if crate::batterycontrol::is_low(studio.battery_level) {
                            ui.label(RichText::new("Low battery").size(10.0).color(ERROR));
                        }
                        let serial = studio
                            .selected_device
                            .clone()
                            .unwrap_or_else(|| "emulator-5554".to_string());
                        let plan =
                            crate::batterycontrol::low_battery_plan(&serial, studio.battery_level);
                        for command in &plan {
                            ui.label(RichText::new(command).monospace().size(10.0));
                        }
                        if ui.small_button("Copy plan").clicked() {
                            copy = Some(plan.join("\n"));
                        }
                        if ui
                            .add_enabled(
                                studio.selected_device.is_some(),
                                egui::Button::new("Apply"),
                            )
                            .on_hover_text("Apply the level, verify it, then restore the device")
                            .clicked()
                        {
                            apply_battery = true;
                        }
                        if let Some((message, ok)) = battery_outcome_text(
                            studio.battery_captured.as_ref(),
                            studio.battery_error.as_deref(),
                        ) {
                            ui.label(
                                RichText::new(message)
                                    .size(10.0)
                                    .color(if ok { RUN_GREEN } else { ERROR }),
                            );
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("Session recording").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(ui, "Bitrate", &mut studio.record_bitrate, "4M");
                        ui.add(
                            egui::Slider::new(&mut studio.record_time_limit, 0..=180)
                                .text("time limit s"),
                        );
                        let serial = studio
                            .selected_device
                            .clone()
                            .unwrap_or_else(|| "emulator-5554".to_string());
                        let remote = crate::sessionrecord::default_remote();
                        let bitrate = if studio.record_bitrate.trim().is_empty() {
                            None
                        } else {
                            Some(studio.record_bitrate.trim())
                        };
                        let time_limit = if studio.record_time_limit == 0 {
                            None
                        } else {
                            Some(studio.record_time_limit)
                        };
                        let args =
                            crate::sessionrecord::start_args(&serial, remote, bitrate, time_limit);
                        let start = format!("adb {}", args.join(" "));
                        ui.label(RichText::new(&start).monospace().size(10.0));
                        if ui.small_button("Copy start").clicked() {
                            copy = Some(start);
                        }
                        let stop = crate::sessionrecord::stop_command(&serial);
                        ui.label(RichText::new(&stop).monospace().size(10.0));
                        if ui.small_button("Copy stop").clicked() {
                            copy = Some(stop);
                        }
                        let (can_start, can_retry, can_play) =
                            recording_actions(studio.record_phase);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    can_start && studio.selected_device.is_some(),
                                    egui::Button::new("Start"),
                                )
                                .clicked()
                            {
                                record = true;
                            }
                            if ui
                                .add_enabled(can_retry, egui::Button::new("Retry save"))
                                .clicked()
                            {
                                retry_save = true;
                            }
                            if ui
                                .add_enabled(can_play, egui::Button::new("Play"))
                                .clicked()
                            {
                                play = true;
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "phase: {}",
                                studio.record_phase.label()
                            ))
                            .size(10.0)
                            .color(MUTED),
                        );
                        if let Some(path) = &studio.record_saved_path {
                            ui.label(RichText::new(path).monospace().size(9.5).color(MUTED));
                        }
                        if let Some(error) = &studio.record_error {
                            ui.label(RichText::new(error).size(10.0).color(ERROR));
                        }
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("AVD maintenance").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        field_row(ui, "AVD", &mut studio.avd_name, "Pixel_10a");
                        field_row(ui, "New name", &mut studio.avd_new_name, "Pixel_10a_copy");
                        let home = "%USERPROFILE%\\.android\\avd";
                        match crate::avdrename::rename_plan(
                            home,
                            &studio.avd_name,
                            &studio.avd_new_name,
                        ) {
                            Ok(moves) => {
                                for (from, to) in &moves {
                                    ui.label(
                                        RichText::new(format!("{from} -> {to}"))
                                            .monospace()
                                            .size(10.0),
                                    );
                                }
                                if ui.small_button("Copy rename plan").clicked() {
                                    copy = Some(
                                        moves
                                            .iter()
                                            .map(|(from, to)| {
                                                format!(
                                                    "Move-Item -LiteralPath '{from}' -Destination '{to}'"
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                            .join("\n"),
                                    );
                                }
                            }
                            Err(message) => {
                                ui.label(RichText::new(message).size(10.0).color(ERROR));
                            }
                        }
                        if ui.small_button("Wipe plan").clicked() {
                            copy = Some(format!(
                                "{}\n{}",
                                crate::avdwipe::confirm_prompt(&studio.avd_name),
                                crate::avdwipe::emulator_args(&studio.avd_name).join(" ")
                            ));
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !studio.avd_name.trim().is_empty()
                                        && !studio.avd_new_name.trim().is_empty(),
                                    egui::Button::new("Rename"),
                                )
                                .on_hover_text("Persist the new AVD name and keep its data")
                                .clicked()
                            {
                                rename_avd = true;
                            }
                            if let Some((message, color)) =
                                studio.banner.as_ref().and_then(banner_line)
                            {
                                ui.label(RichText::new(message).size(9.5).color(color));
                            }
                        });
                        ui.label(
                            RichText::new(avd_list_text(&studio.avd_names))
                                .size(9.5)
                                .color(MUTED),
                        );
                        ui.separator();
                        field_row(ui, "Wipe AVD", &mut studio.avd_wipe_name, "Pixel_10a");
                        ui.label(
                            RichText::new(format!("Type {} to confirm:", studio.avd_wipe_name))
                                .size(9.5)
                                .color(MUTED),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut studio.avd_wipe_typed)
                                .hint_text(&studio.avd_wipe_name)
                                .desired_width(220.0),
                        );
                        let can_wipe = crate::avdwipe::confirm(
                            studio.avd_wipe_name.trim(),
                            &studio.avd_wipe_typed,
                        )
                        .is_ok();
                        if ui
                            .add_enabled(can_wipe, egui::Button::new("Wipe"))
                            .on_hover_text("Delete this AVD's writable data (irreversible)")
                            .clicked()
                        {
                            wipe = true;
                        }
                        if let Some(outcome) = &studio.avd_wipe_outcome {
                            ui.label(
                                RichText::new(wipe_outcome_text(outcome))
                                    .size(10.0)
                                    .color(if outcome.verified { RUN_GREEN } else { WARNING }),
                            );
                        }
                        ui.label(
                            RichText::new(crate::avdrename::retain_data_note())
                                .size(9.5)
                                .color(MUTED),
                        );
                    });
                    egui::CollapsingHeader::new(
                        RichText::new("System images").strong().size(11.0),
                    )
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Paste `sdkmanager --list` output:")
                                .size(10.0)
                                .color(MUTED),
                        );
                        ui.add(
                            egui::TextEdit::multiline(&mut studio.image_listing)
                                .desired_rows(4)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        );
                        if ui.button("Parse").clicked() {
                            load_images = true;
                        }
                        let host = crate::imagefilter::host_abi();
                        let filtered =
                            crate::imagefilter::filter(&studio.system_images, None, host);
                        for image in filtered.iter().take(20) {
                            ui.label(
                                RichText::new(crate::imagefilter::label(image))
                                    .monospace()
                                    .size(10.5),
                            );
                        }
                        if let Some(best) =
                            crate::imagefilter::default_choice(&studio.system_images)
                        {
                            ui.label(
                                RichText::new(format!(
                                    "Recommended: {}",
                                    crate::imagefilter::label(best)
                                ))
                                .size(10.5)
                                .color(MUTED),
                            );
                        }
                    });
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if sign_in {
        match studio.sign_in_remote_device() {
            Ok(()) => {
                studio.banner = Some(Banner::Info(
                    "Signed in to the remote device provider.".to_string(),
                ));
            }
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if sign_out {
        let released = studio.sign_out_remote_device();
        let message = if released.is_empty() {
            "Signed out; no remote devices were held.".to_string()
        } else {
            format!(
                "Signed out; released {}.",
                released
                    .iter()
                    .map(crate::remotedevice::display)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        studio.banner = Some(Banner::Info(message));
    }
    if reserve {
        if let Err(message) = studio.reserve_remote_device() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(index) = release {
        let command = studio.release_remote_device(index);
        if !command.is_empty() {
            copy = Some(command);
        }
    }
    if snapshot_save {
        if let Err(message) =
            studio.run_snapshot_action(crate::emulatorsnapshot::SnapshotAction::Save)
        {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if snapshot_restore {
        if let Err(message) =
            studio.run_snapshot_action(crate::emulatorsnapshot::SnapshotAction::Restore)
        {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if load_snapshots {
        studio.load_snapshots();
    }
    if load_route {
        studio.load_location_route();
    }
    if start_replay {
        if let Err(message) = studio.start_location_replay() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if stop_replay {
        studio.stop_location_replay();
    }
    if next_posture {
        studio.next_posture();
    }
    if wipe {
        let _ = studio.wipe_avd();
    }
    if record {
        let _ = studio.record_device_session();
    }
    if retry_save {
        let _ = studio.retry_recording_save();
    }
    if play {
        if let Err(message) = studio.play_recording() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if apply_battery {
        let _ = studio.simulate_low_battery();
    }
    if deploy_multi {
        let serials: Vec<String> = studio
            .devices
            .iter()
            .map(|device| device.serial.clone())
            .collect();
        match studio.deploy_to_devices(&serials) {
            Ok(()) => {}
            // A partial failure keeps the summary banner and the per-device rows.
            Err(message) if studio.multi_device_outcomes.is_empty() => {
                studio.banner = Some(Banner::Error(message));
            }
            Err(_) => {}
        }
    }
    if launch {
        if let Err(message) = studio.launch_configured_activity() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if deliver {
        if let Err(message) = studio.deliver_deep_link() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if install_only {
        if let Err(message) = studio.deploy_only_to_device() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if load_images {
        studio.load_system_images();
    }
    if rotate {
        let _ = studio.apply_rotation();
    }
    if rename_avd {
        let old = studio.avd_name.clone();
        let new = studio.avd_new_name.clone();
        if let Err(message) = studio.rename_avd(&old, &new) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(apks) = install_splits {
        if let Err(message) = studio.install_split_apks(&apks) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(text) = copy.filter(|text| !text.is_empty()) {
        ui.ctx().copy_text(text);
    }
    if close {
        studio.device_tools_open = false;
    }
}

/// One-line progress for the location replay controls.
fn location_step_text(step: &crate::locationroute::Step) -> String {
    use crate::locationroute::Step;
    match step {
        Step::Waiting { next_at_ms } => match next_at_ms {
            Some(at) => format!("Waiting for the next fix at {at} ms."),
            None => "Waiting for the next fix.".to_string(),
        },
        Step::Sent { command, .. } => format!("Sent {command}"),
        Step::Applied { point } => {
            format!("Guest confirmed {:.6},{:.6}.", point.lat, point.lon)
        }
        Step::Unchanged { point } => format!(
            "Guest still at the previous point; waiting for {:.6},{:.6}.",
            point.lat, point.lon
        ),
        Step::Elsewhere { point, reported } => format!(
            "Guest reports {:.6},{:.6} instead of {:.6},{:.6}.",
            reported.lat, reported.lon, point.lat, point.lon
        ),
        Step::Failed { message, .. } => format!("Replay stopped: {message}"),
        Step::Done { applied, total } => format!("{applied} of {total} fixes confirmed."),
    }
}
