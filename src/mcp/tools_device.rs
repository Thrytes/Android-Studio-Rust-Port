//! Android device, emulator, application and logcat MCP tools.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::jobs;
use super::state::*;
use super::tools_build::pick_variant;

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    _cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "device_list" => device_list(args),
        "device_get_info" => device_get_info(args),
        "emulator_list" => emulator_list(args),
        "emulator_start" => emulator_start(state, args),
        "emulator_stop" => emulator_stop(state, args),
        "app_install" => app_install(state, args),
        "app_launch" => app_launch(state, args),
        "app_stop" => app_stop(state, args),
        "logcat_start" => logcat_start(state, args),
        "logcat_read" => logcat_read(state, args),
        "logcat_stop" => logcat_stop(state, args),
        _ => return None,
    };
    Some(result)
}

fn unavailable(tool: &str, reason: &str, mut extra: Value) -> Outcome {
    if let Some(object) = extra.as_object_mut() {
        object.insert("available".to_string(), json!(false));
        object.insert("tool".to_string(), json!(tool));
        object.insert("reason".to_string(), json!(reason));
    }
    Outcome::ok(format!("{tool} unavailable: {reason}\n"), extra)
}

pub(super) fn adb_for(args: &Value) -> Result<PathBuf, ToolErr> {
    if let Some(explicit) = arg_str(args, "adb") {
        let path = PathBuf::from(&explicit);
        if path.is_file() {
            return Ok(path);
        }
        return Err((-32602, format!("adb path does not exist: {explicit}")));
    }
    if let Ok(from_env) = std::env::var("RSTUDIO_MCP_ADB") {
        if !from_env.trim().is_empty() {
            let path = PathBuf::from(from_env);
            if path.is_file() {
                return Ok(path);
            }
            return Err((
                -32603,
                format!("RSTUDIO_MCP_ADB does not exist: {}", path.display()),
            ));
        }
    }
    crate::adb::locate(None).map_err(|message| (-32603, message))
}

fn sdk_for(args: &Value) -> Result<crate::sdk::SdkLocation, ToolErr> {
    let explicit = arg_str(args, "sdk").map(PathBuf::from).or_else(|| {
        ["ANDROID_SDK_ROOT", "ANDROID_HOME"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok())
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
    });
    crate::sdk::discover(explicit.as_deref())
        .map_err(|message| (-32603, format!("Android SDK not available: {message}")))
}

fn emulator_path(args: &Value) -> Result<PathBuf, ToolErr> {
    if let Some(explicit) = arg_str(args, "emulator") {
        let path = PathBuf::from(&explicit);
        if path.is_file() {
            return Ok(path);
        }
        return Err((-32602, format!("emulator path does not exist: {explicit}")));
    }
    if let Ok(from_env) = std::env::var("RSTUDIO_MCP_EMULATOR") {
        let path = PathBuf::from(from_env);
        if path.is_file() {
            return Ok(path);
        }
    }
    let sdk = sdk_for(args)?;
    sdk.emulator.ok_or((
        -32603,
        format!(
            "Android emulator not found in SDK at {}",
            sdk.root.display()
        ),
    ))
}

pub(super) fn serial_arg(args: &Value) -> Option<String> {
    arg_str(args, "serial").or_else(|| arg_str(args, "device"))
}

pub(super) fn select_serial(adb: &Path, args: &Value) -> Result<String, ToolErr> {
    let devices = crate::adb::list_devices(adb).map_err(|message| (-32603, message))?;
    crate::adb::select_device(&devices, serial_arg(args).as_deref()).map_err(|message| (-32603, message))
}

fn kind_name(kind: crate::devices::DeviceKind) -> &'static str {
    kind.as_str()
}

fn state_name(state: crate::devices::DeviceState) -> &'static str {
    use crate::devices::DeviceState;
    match state {
        DeviceState::Online => "online",
        DeviceState::Offline => "offline",
        DeviceState::Unauthorized => "unauthorized",
        DeviceState::Booting => "booting",
        DeviceState::Disconnected => "disconnected",
    }
}

fn remu_for(args: &Value) -> Option<PathBuf> {
    if let Some(explicit) = arg_str(args, "remu") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    for name in ["RSTUDIO_MCP_REMU", "RUSTUDIO_REMU"] {
        if let Ok(value) = std::env::var(name) {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    crate::remu::locate(None, None, exe_dir.as_deref())
}

fn device_json(device: &crate::devices::DeviceInfo) -> Value {
    json!({
        "serial": device.serial,
        "kind": kind_name(device.kind),
        "connection": device.connection.as_str(),
        "provider": device.provider.as_str(),
        "engine": device.engine.map(|engine| engine.as_str()),
        "state": state_name(device.state),
        "model": device.model,
        "android_version": device.android_version,
        "api_level": device.api_level,
        "avd": device.avd,
    })
}

fn device_list(args: &Value) -> ToolOut {
    let adb = match adb_for(args) {
        Ok(adb) => adb,
        Err((_, reason)) => return Ok(unavailable("device_list", &reason, json!({}))),
    };
    let remu = remu_for(args);
    let mut devices = match crate::devices::discover(&adb, remu.as_deref(), None) {
        Ok(devices) => devices,
        Err(message) => return Err((-32603, message)),
    };
    let details = opt_bool(args, "details", false)?;
    if details {
        for device in &mut devices {
            if !matches!(device.state, crate::devices::DeviceState::Online) {
                continue;
            }
            if let Ok(props) = crate::adb::shell(&adb, &device.serial, "getprop") {
                let (version, api) = crate::devices::parse_getprop(&props);
                device.android_version = version;
                device.api_level = api;
            }
            if device.provider == crate::devices::DeviceProvider::AndroidEmulator {
                if let Ok(name) = crate::adb::avd_name(&adb, &device.serial) {
                    let name = name
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty() && *line != "OK")
                        .unwrap_or("")
                        .to_string();
                    if !name.is_empty() {
                        device.avd = Some(name);
                    }
                }
            }
        }
    }
    let awaiting = crate::devices::awaiting_approval(&devices);
    let devices_json: Vec<Value> = devices.iter().map(device_json).collect();
    let mut text = format!("{} device(s) via {}\n", devices.len(), display_path(&adb));
    for device in &devices_json {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}",
            device["serial"].as_str().unwrap_or_default(),
            device["state"].as_str().unwrap_or_default(),
            device["kind"].as_str().unwrap_or_default(),
            device["model"].as_str().unwrap_or_default()
        ));
        if let Some(avd) = device["avd"].as_str().filter(|avd| !avd.is_empty()) {
            text.push_str(&format!("\tavd: {avd}"));
        }
        text.push('\n');
    }
    if let Some(hint) = crate::devices::approval_hint(&devices) {
        text.push_str(&format!("{hint}\n"));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "available": true,
            "adb": display_path(&adb),
            "devices": devices_json,
            "count": devices_json.len(),
            "awaiting_approval": awaiting,
        }),
    ))
}

fn parse_prop_map(props: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in props.lines() {
        let line = line.trim();
        if let Some(inner) = line.strip_prefix('[') {
            if let Some((key, value)) = inner.split_once("]: [") {
                if let Some(value) = value.strip_suffix(']') {
                    map.insert(key.to_string(), value.to_string());
                }
            }
        }
    }
    map
}

fn device_get_info(args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let props = crate::adb::shell(&adb, &serial, "getprop")
        .map_err(|message| (-32603, format!("could not read device properties: {message}")))?;
    let map = parse_prop_map(&props);
    let (version, api) = crate::devices::parse_getprop(&props);
    let get = |key: &str| map.get(key).cloned().unwrap_or_default();
    let remu = remu_for(args);
    let listed = crate::devices::discover(&adb, remu.as_deref(), None).ok();
    let classified = listed
        .as_ref()
        .and_then(|devices| devices.iter().find(|device| device.serial == serial).cloned())
        .map(|device| crate::devices::DeviceClassification {
            kind: device.kind,
            connection: device.connection,
            provider: device.provider,
            engine: device.engine,
        })
        .unwrap_or_else(|| crate::devices::classification(&serial, Some(&map), &[]));
    let mut avd = get("ro.boot.qemu.avd_name");
    if avd.is_empty() && classified.provider == crate::devices::DeviceProvider::AndroidEmulator {
        if let Ok(name) = crate::adb::avd_name(&adb, &serial) {
            avd = name
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && *line != "OK")
                .unwrap_or("")
                .to_string();
        }
    }
    let structured = json!({
        "available": true,
        "serial": serial,
        "kind": kind_name(classified.kind),
        "connection": classified.connection.as_str(),
        "provider": classified.provider.as_str(),
        "engine": classified.engine.map(|engine| engine.as_str()),
        "model": get("ro.product.model"),
        "manufacturer": get("ro.product.manufacturer"),
        "brand": get("ro.product.brand"),
        "device": get("ro.product.device"),
        "android_version": version,
        "api_level": api,
        "abi": get("ro.product.cpu.abi"),
        "boot_completed": get("sys.boot_completed") == "1",
        "avd": if avd.is_empty() { Value::Null } else { json!(avd) },
        "properties": {
            "ro.build.version.release": get("ro.build.version.release"),
            "ro.build.version.sdk": get("ro.build.version.sdk"),
            "ro.product.model": get("ro.product.model"),
            "ro.product.manufacturer": get("ro.product.manufacturer"),
            "ro.product.cpu.abi": get("ro.product.cpu.abi"),
            "sys.boot_completed": get("sys.boot_completed"),
        },
    });
    let mut text = format!("device {serial}\n");
    text.push_str(&format!(
        "model: {}\nandroid: {} (API {})\nabi: {}\nbooted: {}\n",
        structured["model"].as_str().unwrap_or("unknown"),
        if version.is_empty() { "unknown" } else { &version },
        api.map(|api| api.to_string()).unwrap_or_else(|| "unknown".to_string()),
        structured["abi"].as_str().unwrap_or("unknown"),
        structured["boot_completed"].as_bool().unwrap_or(false),
    ));
    if let Some(avd) = structured["avd"].as_str() {
        text.push_str(&format!("avd: {avd}\n"));
    }
    Ok(Outcome::ok(text, structured))
}

// ------------------------------------------------------------- emulator

fn avd_home() -> PathBuf {
    std::env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join(".android").join("avd"))
        })
        .unwrap_or_else(|| PathBuf::from(".android").join("avd"))
}

fn read_avd_details(home: &Path, name: &str) -> Option<crate::avd::AvdInfo> {
    let ini_path = home.join(format!("{name}.ini"));
    let ini_text = fs::read_to_string(&ini_path).unwrap_or_default();
    let values = crate::avd::parse_ini(&ini_text);
    let mut avd_dir = values
        .get("path")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(format!("{name}.avd")));
    if !avd_dir.is_absolute() {
        avd_dir = home.join(avd_dir);
    }
    let config_text = fs::read_to_string(avd_dir.join("config.ini")).ok()?;
    let config = crate::avd::parse_ini(&config_text);
    Some(crate::avd::from_ini(name, &avd_dir, &config))
}

fn emulator_list(args: &Value) -> ToolOut {
    let emulator = match emulator_path(args) {
        Ok(emulator) => emulator,
        Err((_, reason)) => return Ok(unavailable("emulator_list", &reason, json!({}))),
    };
    let mut command = Command::new(&emulator);
    command.arg("-list-avds").stdin(std::process::Stdio::null());
    crate::processext::hide_window(&mut command);
    let output = match command.output() {
        Ok(output) => output,
        Err(error) => {
            return Ok(unavailable(
                "emulator_list",
                &format!("could not run emulator {}: {error}", emulator.display()),
                json!({"emulator": display_path(&emulator)}),
            ));
        }
    };
    if !output.status.success() {
        return Err((
            -32603,
            format!(
                "emulator -list-avds failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    let mut names: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('[') && !line.contains("INFO"))
        .map(str::to_string)
        .collect();
    let home = avd_home();
    if names.is_empty() && home.is_dir() {
        if let Ok(entries) = fs::read_dir(&home) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Some(name) = entry.file_name().to_string_lossy().strip_suffix(".avd") {
                        names.push(name.to_string());
                    }
                }
            }
        }
    }
    names.sort();
    names.dedup();
    let running_serials: Vec<(String, String)> = match adb_for(args) {
        Ok(adb) => crate::adb::list_devices(&adb)
            .unwrap_or_default()
            .into_iter()
            .filter(|device| device.serial.starts_with("emulator-"))
            .filter_map(|device| {
                let avd = crate::adb::avd_name(&adb, &device.serial).ok()?;
                let avd = avd
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && *line != "OK")?
                    .to_string();
                Some((avd, device.serial))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    let avds_json: Vec<Value> = names
        .iter()
        .map(|name| {
            let running = running_serials
                .iter()
                .find(|(avd, _)| avd == name)
                .map(|(_, serial)| serial.clone());
            let details = read_avd_details(&home, name);
            json!({
                "name": name,
                "running": running.is_some(),
                "running_serial": running,
                "target": details.as_ref().map(|d| d.target.clone()),
                "abi": details.as_ref().map(|d| d.abi.clone()),
                "device": details.as_ref().map(|d| d.device.clone()),
                "ram_mb": details.as_ref().and_then(|d| d.ram_mb),
                "path": details.as_ref().map(|d| display_path(&d.path)),
            })
        })
        .collect();
    let mut text = format!(
        "{} AVD(s) via {} (home {})\n",
        avds_json.len(),
        display_path(&emulator),
        display_path(&home)
    );
    for avd in &avds_json {
        text.push_str(&format!(
            "{}{}\n",
            avd["name"].as_str().unwrap_or_default(),
            avd["running_serial"]
                .as_str()
                .map(|serial| format!(" (running on {serial})"))
                .unwrap_or_default()
        ));
    }
    if avds_json.is_empty() {
        text.push_str("no AVDs defined\n");
    }
    Ok(Outcome::ok(
        text,
        json!({
            "available": true,
            "emulator": display_path(&emulator),
            "avd_home": display_path(&home),
            "avds": avds_json,
            "count": avds_json.len(),
        }),
    ))
}

fn emulator_start(state: &mut McpState, args: &Value) -> ToolOut {
    let avd = req_str(args, "avd").or_else(|_| req_str(args, "name"))?;
    if let Err(message) = crate::avd::validate_name(&avd) {
        return Err((-32602, message));
    }
    let emulator = emulator_path(args)?;
    let cold_boot = opt_bool(args, "cold_boot", false)?;
    let headless = !opt_bool(args, "window", false)?;
    let mut launch_args = crate::emulator::launch_args(&avd, cold_boot);
    if headless {
        launch_args.push("-no-window".to_string());
    }
    let mut command = Command::new(&emulator);
    command.args(&launch_args);
    let cwd = if args.get("project").is_some_and(|value| !value.is_null()) {
        project_from_args(args)?
    } else {
        std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir())
    };
    let workspace = if args.get("project").is_some_and(|value| !value.is_null())
        || args.get("workspace").is_some_and(|value| !value.is_null())
    {
        let index = state.ensure_workspace(args)?;
        Some(state.workspaces[index].id.clone())
    } else {
        None
    };
    let project = Some(cwd.clone());
    let shown = format!("{} {}", display_path(&emulator), launch_args.join(" "));
    let job = jobs::spawn_process_job(
        &mut state.jobs,
        "emulator",
        &format!("Emulator {avd}"),
        project,
        workspace,
        command,
        &cwd,
        shown,
        None,
    )?;
    let mut structured = job.status_value();
    if let Some(object) = structured.as_object_mut() {
        object.insert("avd".to_string(), json!(avd));
        object.insert("headless".to_string(), json!(headless));
        object.insert("cold_boot".to_string(), json!(cold_boot));
        object.insert(
            "note".to_string(),
            json!("the emulator runs as a background job; use device_list or wait_for_boot to check readiness and emulator_stop to stop it"),
        );
    }
    Ok(Outcome::ok(
        format!(
            "started emulator job {} for AVD {avd}{}\n",
            job.id,
            if headless { " (headless)" } else { "" }
        ),
        structured,
    ))
}

fn emulator_stop(state: &mut McpState, args: &Value) -> ToolOut {
    let serial = serial_arg(args);
    let avd = arg_str(args, "avd").or_else(|| arg_str(args, "name"));
    let job_id = arg_str(args, "job_id");
    if serial.is_none() && avd.is_none() && job_id.is_none() {
        return Err((
            -32602,
            "pass serial, avd or job_id to identify the emulator to stop".to_string(),
        ));
    }
    let mut killed_serials: Vec<String> = Vec::new();
    let mut cancelled_jobs: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut methods: Vec<String> = Vec::new();
    if let Some(serial) = &serial {
        let adb = adb_for(args)?;
        match crate::adb::emu_kill(&adb, serial) {
            Ok(_) => {
                killed_serials.push(serial.clone());
                methods.push("adb emu kill".to_string());
            }
            Err(message) => errors.push(message),
        }
    }
    if let Some(avd_name) = &avd {
        if serial.is_none() {
            if let Ok(adb) = adb_for(args) {
                if let Ok(raw) = crate::adb::devices_long(&adb) {
                    for device in crate::devices::parse_devices(&raw) {
                        if !device.serial.starts_with("emulator-") {
                            continue;
                        }
                        let name = crate::adb::avd_name(&adb, &device.serial)
                            .ok()
                            .and_then(|text| {
                                text.lines()
                                    .map(str::trim)
                                    .find(|line| !line.is_empty() && *line != "OK")
                                    .map(str::to_string)
                            });
                        if name.as_deref() == Some(avd_name.as_str()) {
                            match crate::adb::emu_kill(&adb, &device.serial) {
                                Ok(_) => {
                                    killed_serials.push(device.serial.clone());
                                    methods.push("adb emu kill".to_string());
                                }
                                Err(message) => errors.push(message),
                            }
                        }
                    }
                }
            }
        }
        let mut jobs = state.jobs.list(None, None);
        jobs.reverse();
        for job in jobs {
            if job.kind == "emulator"
                && job.label.to_ascii_lowercase().contains(&avd_name.to_ascii_lowercase())
                && job.status_value()["done"].as_bool() == Some(false)
            {
                job.cancel();
                cancelled_jobs.push(job.id.clone());
                methods.push("job cancel".to_string());
            }
        }
    }
    if let Some(job_id) = &job_id {
        let job = state
            .jobs
            .get(job_id)
            .ok_or((-32602, format!("unknown job: {job_id}")))?;
        if job.status_value()["done"].as_bool() == Some(true) {
            errors.push(format!("job {job_id} is already done"));
        } else {
            job.cancel();
            cancelled_jobs.push(job.id.clone());
            methods.push("job cancel".to_string());
        }
    }
    let stopped = !killed_serials.is_empty() || !cancelled_jobs.is_empty();
    if !stopped && !errors.is_empty() {
        return Err((-32603, errors.join("; ")));
    }
    methods.sort();
    methods.dedup();
    let mut text = format!("emulator stop requested: {}\n", methods.join(", "));
    for serial in &killed_serials {
        text.push_str(&format!("killed {serial}\n"));
    }
    for job in &cancelled_jobs {
        text.push_str(&format!("cancel requested for job {job}\n"));
    }
    for error in &errors {
        text.push_str(&format!("note: {error}\n"));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "stopped": stopped,
            "killed_serials": killed_serials,
            "cancelled_jobs": cancelled_jobs,
            "methods": methods,
            "errors": errors,
        }),
    ))
}

// ------------------------------------------------------------ application

pub(super) fn package_for_args(state: &mut McpState, args: &Value) -> Result<String, ToolErr> {
    if let Some(package) = arg_str(args, "package")
        .or_else(|| arg_str(args, "app_id"))
        .or_else(|| arg_str(args, "application_id"))
    {
        if package.trim().is_empty() {
            return Err((-32602, "package must not be empty".to_string()));
        }
        return Ok(package);
    }
    if args.get("project").is_some_and(|value| !value.is_null())
        || args.get("workspace").is_some_and(|value| !value.is_null())
    {
        let index = state.ensure_workspace(args)?;
        let model = workspace_model(state, index, false)?;
        let module = arg_str(args, "module");
        let variant = arg_str(args, "variant");
        let chosen = pick_variant(&model, module.as_deref(), variant.as_deref())?;
        return Ok(chosen.application_id);
    }
    Err((
        -32602,
        "missing package argument (or pass project to resolve the application id from the synced model)"
            .to_string(),
    ))
}

fn app_install(state: &mut McpState, args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let explicit_apk = arg_str(args, "apk");
    let (apk_path, package, application_id, module, variant_name) = if let Some(apk_arg) = explicit_apk {
        let path = if args.get("project").is_some_and(|value| !value.is_null()) {
            let root = project_from_args(args)?;
            resolve_in_project(&root, &apk_arg)?
        } else {
            PathBuf::from(&apk_arg)
        };
        if !path.is_file() {
            return Err((-32603, format!("APK not found: {}", path.display())));
        }
        let package = arg_str(args, "package").unwrap_or_default();
        (path, package.clone(), package, None, None)
    } else {
        let (index, root) = state.root_for_args(args)?;
        let task = if let Some(task) = arg_str(args, "task") {
            crate::apk::validate_task(&task).map_err(|message| (-32602, message))?
        } else {
            let model = workspace_model(state, index, false)?;
            let chosen = pick_variant(
                &model,
                arg_str(args, "module").as_deref(),
                arg_str(args, "variant").as_deref(),
            )?;
            crate::apk::validate_task(&chosen.task()).map_err(|message| (-32602, message))?
        };
        let info = crate::apk::resolve_with(&root, &task, None)
            .map_err(|message| (-32603, format!("could not resolve APK: {message}")))?;
        (
            info.apk,
            info.application_id.clone(),
            info.application_id,
            Some(info.module),
            Some(info.variant),
        )
    };
    crate::adb::install(&adb, &serial, &apk_path).map_err(|message| (-32603, message))?;
    let apk_shown = display_path(&apk_path);
    let text = if package.is_empty() {
        format!("installed {apk_shown} on {serial}\n")
    } else {
        format!("installed {package} from {apk_shown} on {serial}\n")
    };
    let mut structured = json!({
        "installed": true,
        "serial": serial,
        "apk": apk_shown,
        "package": if package.is_empty() { Value::Null } else { json!(package) },
        "application_id": if application_id.is_empty() { Value::Null } else { json!(application_id) },
    });
    if let Some(object) = structured.as_object_mut() {
        if let Some(module) = module {
            object.insert("module".to_string(), json!(module));
        }
        if let Some(variant) = variant_name {
            object.insert("variant".to_string(), json!(variant));
        }
    }
    Ok(Outcome::ok(text, structured))
}

fn app_launch(state: &mut McpState, args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let package = package_for_args(state, args)?;
    if !package
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
    {
        return Err((-32602, format!("invalid package name: {package}")));
    }
    let component = crate::adb::resolve_launcher(&adb, &serial, &package)
        .map_err(|message| (-32603, message))?;
    crate::adb::launch(&adb, &serial, &component).map_err(|message| (-32603, message))?;
    Ok(Outcome::ok(
        format!("launched {component} on {serial}\n"),
        json!({
            "launched": true,
            "serial": serial,
            "package": package,
            "component": component,
        }),
    ))
}

fn app_stop(state: &mut McpState, args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let package = package_for_args(state, args)?;
    if !package
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
    {
        return Err((-32602, format!("invalid package name: {package}")));
    }
    crate::adb::shell(&adb, &serial, &format!("am force-stop {package}"))
        .map_err(|message| (-32603, format!("could not stop {package}: {message}")))?;
    Ok(Outcome::ok(
        format!("stopped {package} on {serial}\n"),
        json!({
            "stopped": true,
            "serial": serial,
            "package": package,
        }),
    ))
}

// ---------------------------------------------------------------- logcat

fn level_name(level: crate::logcatfilter::Level) -> &'static str {
    use crate::logcatfilter::Level;
    match level {
        Level::Verbose => "verbose",
        Level::Debug => "debug",
        Level::Info => "info",
        Level::Warn => "warn",
        Level::Error => "error",
        Level::Fatal => "fatal",
    }
}

fn query_json(query: &crate::logcatfilter::Query) -> Value {
    json!({
        "minimum": level_name(query.minimum),
        "tags": query.tags,
        "pids": query.pids,
        "processes": query.processes,
        "packages": query.packages,
        "text": query.text,
    })
}

fn is_default_query(query: &crate::logcatfilter::Query) -> bool {
    matches!(query.minimum, crate::logcatfilter::Level::Verbose)
        && query.tags.is_empty()
        && query.pids.is_empty()
        && query.processes.is_empty()
        && query.packages.is_empty()
        && query.text.is_none()
}

fn logcat_start(state: &mut McpState, args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let query_text = arg_str(args, "query").unwrap_or_default();
    let mut query = crate::logcatfilter::Query::parse(&query_text);
    if let Some(level) = arg_str(args, "level") {
        let parsed = crate::logcatfilter::Query::parse(&format!("level:{level}"));
        if parsed.minimum != crate::logcatfilter::Level::Verbose {
            query.minimum = parsed.minimum;
        }
    }
    let mut processes = crate::logcatfilter::ProcessTable::new();
    if !query.packages.is_empty() || !query.processes.is_empty() {
        if let Ok(output) = crate::adb::shell(&adb, &serial, "ps -A") {
            processes = crate::logcatfilter::ProcessTable::from_ps_output(&output);
        } else if let Ok(output) = crate::adb::shell(&adb, &serial, "ps") {
            processes = crate::logcatfilter::ProcessTable::from_ps_output(&output);
        }
    }
    let mut stream = crate::adb::LogcatStream::start(&adb, &serial)
        .map_err(|message| (-32603, message))?;
    state.next_logcat += 1;
    let id = format!("logcat{}", state.next_logcat);
    let running = Arc::new(AtomicBool::new(true));
    let cancel = Arc::new(AtomicBool::new(false));
    let buffer = Arc::new(Mutex::new(LogcatBuffer::new()));
    let thread_running = running.clone();
    let thread_cancel = cancel.clone();
    let thread_buffer = buffer.clone();
    let handle = std::thread::spawn(move || {
        loop {
            if thread_cancel.load(Ordering::SeqCst) {
                break;
            }
            let lines = stream.poll(200);
            if lines.is_empty() {
                if stream.exited() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            if let Ok(mut guard) = thread_buffer.lock() {
                for line in lines {
                    guard.push(line);
                }
            }
        }
        stream.stop();
        thread_running.store(false, Ordering::SeqCst);
    });
    let structured = json!({
        "available": true,
        "logcat_id": id,
        "serial": serial,
        "running": true,
        "cursor": 0,
        "query": query_json(&query),
        "note": "long-running stream; read incrementally with logcat_read and close with logcat_stop",
    });
    state.logcats.push(LogcatSession {
        id: id.clone(),
        serial: serial.clone(),
        adb,
        running,
        cancel,
        buffer,
        query,
        processes,
        handle: Some(handle),
    });
    Ok(Outcome::ok(
        format!("started logcat {id} on {serial}\n"),
        structured,
    ))
}

fn logcat_index(state: &McpState, args: &Value) -> Result<usize, ToolErr> {
    if let Some(id) = arg_str(args, "logcat_id") {
        return state
            .logcats
            .iter()
            .position(|session| session.id == id)
            .ok_or((-32602, format!("unknown logcat session: {id}")));
    }
    state
        .logcats
        .len()
        .checked_sub(1)
        .ok_or((-32602, "no logcat session; call logcat_start first".to_string()))
}

fn logcat_read(state: &mut McpState, args: &Value) -> ToolOut {
    let index = logcat_index(state, args)?;
    let cursor = match args.get("cursor") {
        None | Some(Value::Null) => 0,
        Some(value) => value
            .as_u64()
            .ok_or((-32602, "cursor must be a non-negative integer".to_string()))?,
    };
    let max_lines = opt_u64(args, "max_lines", 200)?.clamp(1, 2000) as usize;
    let wait_ms = opt_u64(args, "wait_ms", 0)?.min(5000);
    let deadline = Instant::now() + Duration::from_millis(wait_ms);
    loop {
        let session = &state.logcats[index];
        let (lines, next_cursor, scanned, dropped, running) = {
            let guard = match session.buffer.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            let default_query = is_default_query(&session.query);
            let mut taken = 0usize;
            let mut scanned = 0usize;
            let mut next_cursor = cursor;
            let mut lines: Vec<String> = Vec::new();
            for (seq, line) in &guard.lines {
                if *seq < cursor {
                    continue;
                }
                if taken >= max_lines {
                    break;
                }
                taken += 1;
                scanned += 1;
                next_cursor = *seq + 1;
                if default_query {
                    lines.push(line.clone());
                } else if let Some(entry) = crate::logcatfilter::parse_threadtime(line) {
                    if session.query.matches(&entry, &session.processes) {
                        lines.push(line.clone());
                    }
                }
            }
            (lines, next_cursor, scanned, guard.dropped, session.running.load(Ordering::SeqCst))
        };
        if !lines.is_empty() || !running || Instant::now() >= deadline {
            let session = &state.logcats[index];
            let id = session.id.clone();
            let serial = session.serial.clone();
            let mut text = format!(
                "logcat {id} on {serial} [{}] cursor {cursor} -> {next_cursor}\n",
                if running { "running" } else { "stopped" }
            );
            if lines.is_empty() {
                text.push_str("(no new log lines)\n");
            }
            for line in &lines {
                text.push_str(line);
                text.push('\n');
            }
            return Ok(Outcome::ok(
                text,
                json!({
                    "available": true,
                    "logcat_id": id,
                    "serial": serial,
                    "cursor": cursor,
                    "next_cursor": next_cursor,
                    "lines": lines,
                    "count": lines.len(),
                    "scanned_lines": scanned,
                    "running": running,
                    "dropped_lines": dropped,
                }),
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn logcat_stop(state: &mut McpState, args: &Value) -> ToolOut {
    let id = req_str(args, "logcat_id")?;
    if id == "all" {
        let mut stopped = Vec::new();
        for session in &mut state.logcats {
            let was_running = session.running.load(Ordering::SeqCst);
            session.stop();
            stopped.push(json!({"logcat_id": session.id, "serial": session.serial, "was_running": was_running}));
        }
        state.logcats.clear();
        return Ok(Outcome::ok(
            format!("stopped {} logcat session(s)\n", stopped.len()),
            json!({"stopped": stopped, "count": stopped.len(), "all": true}),
        ));
    }
    let index = logcat_index(state, &json!({"logcat_id": id}))?;
    let session = &mut state.logcats[index];
    let was_running = session.running.load(Ordering::SeqCst);
    session.stop();
    let stopped_id = session.id.clone();
    let stopped_serial = session.serial.clone();
    state.logcats.remove(index);
    Ok(Outcome::ok(
        format!("stopped logcat {stopped_id}\n"),
        json!({
            "available": true,
            "logcat_id": stopped_id,
            "serial": stopped_serial,
            "stopped": true,
            "was_running": was_running,
            "running": false,
        }),
    ))
}
