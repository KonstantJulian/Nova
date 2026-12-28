use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write, BufRead, BufReader};
use sha1::{Digest, Sha1};
use sha2::Sha512;
use zip::ZipArchive;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, Serialize)]
struct PrismInstance { id: String, name: String }
#[derive(Debug, Clone, Serialize)]
struct ModFile { filename: String, display_name: String, enabled: bool, size_bytes: u64 }

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "Could not determine the home directory.".to_string())
}
fn prism_data_dir() -> Result<PathBuf, String> {
    let home = home_dir()?;
    let flatpak = home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher");
    if flatpak.exists() { return Ok(flatpak); }
    Ok(home.join(".local/share/PrismLauncher"))
}
fn app_log_path() -> Result<PathBuf, String> { Ok(home_dir()?.join(".local/state/nova/logs/nova.log")) }
fn append_log(level: &str, message: &str) {
    if let Ok(path) = app_log_path() {
        if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let safe_message = message.replace('\n', " ").replace('\r', " ");
            let _ = writeln!(file, "[{stamp}] [{level}] {safe_message}");
        }
    }
}
fn safe_instance_dir(id: &str) -> Result<PathBuf, String> {
    let mut components = Path::new(id).components();
    let safe = matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    if !safe || id.trim().is_empty() { return Err("Invalid Prism instance ID.".into()); }
    let path = prism_data_dir()?.join("instances").join(id);
    if !path.is_dir() { return Err(format!("Prism profile '{id}' was not found.")); }
    Ok(path)
}
fn read_instance_name(instance_dir: &Path, fallback: &str) -> String {
    let Ok(contents) = fs::read_to_string(instance_dir.join("instance.cfg")) else { return fallback.to_string(); };
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("name=") { let name = value.trim().trim_matches('"'); if !name.is_empty() { return name.to_string(); } }
    }
    fallback.to_string()
}
fn fetch_text(url: &str) -> Result<String, String> {
    let output = Command::new("curl").args(["-fsSL", "--connect-timeout", "8", "--max-time", "25", url]).output()
        .map_err(|e| format!("Could not run curl to retrieve launcher metadata: {e}"))?;
    if !output.status.success() { return Err(format!("Metadata request failed: {}", String::from_utf8_lossy(&output.stderr).trim())); }
    String::from_utf8(output.stdout).map_err(|e| format!("Metadata response was not UTF-8: {e}"))
}
fn valid_version(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')) && value.chars().any(|c| c.is_ascii_digit())
}

#[tauri::command]
fn get_prism_instances() -> Result<Vec<PrismInstance>, String> {
    let dir = prism_data_dir()?.join("instances");
    let entries = fs::read_dir(&dir).map_err(|e| format!("Cannot read Prism profiles at {}: {e}", dir.display()))?;
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read profile entry: {e}"))?;
        let path = entry.path();
        if !path.is_dir() || !path.join("instance.cfg").is_file() { continue; }
        let Some(id) = path.file_name().and_then(|v| v.to_str()).map(str::to_string) else { continue; };
        result.push(PrismInstance { name: read_instance_name(&path, &id), id });
    }
    result.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(result)
}

#[tauri::command]
fn launch_prism_instance(id: String) -> Result<(), String> {
    safe_instance_dir(&id)?;
    const APP_ID: &str = "org.prismlauncher.PrismLauncher";
    let mut child = Command::new("flatpak")
        .args(["run", APP_ID, "--launch", id.as_str()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start Prism Launcher: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    append_log("INFO", &format!("Started Prism CLI for instance {id}"));
    std::thread::spawn(move || {
        let out_thread = stdout.map(|stream| std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().flatten() { append_log("INFO", &format!("Prism: {line}")); }
        }));
        let err_thread = stderr.map(|stream| std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().flatten() { append_log("WARN", &format!("Prism: {line}")); }
        }));
        match child.wait() {
            Ok(status) => append_log("INFO", &format!("Prism process exited with {status}")),
            Err(error) => append_log("ERROR", &format!("Could not wait for Prism process: {error}")),
        }
        if let Some(handle) = out_thread { let _ = handle.join(); }
        if let Some(handle) = err_thread { let _ = handle.join(); }
    });
    Ok(())
}


fn set_ini_general_value(contents: &str, key: &str, value: &str) -> String {
    let lines: Vec<&str> = contents.lines().collect();
    let mut output: Vec<String> = Vec::new();
    let mut in_general = false;
    let mut found_section = false;
    let mut replaced = false;
    for line in &lines {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_general && !replaced {
                output.push(format!("{key}={value}"));
                replaced = true;
            }
            in_general = trimmed.eq_ignore_ascii_case("[General]");
            if in_general { found_section = true; }
            output.push((*line).to_string());
            continue;
        }
        if in_general && trimmed.split_once('=').map(|(k, _)| k.trim().eq_ignore_ascii_case(key)).unwrap_or(false) {
            output.push(format!("{key}={value}"));
            replaced = true;
        } else {
            output.push((*line).to_string());
        }
    }
    if in_general && !replaced { output.push(format!("{key}={value}")); replaced = true; }
    if !found_section {
        output.push("[General]".to_string());
        output.push(format!("{key}={value}"));
    } else if !replaced {
        output.push(format!("{key}={value}"));
    }
    output.join("\n") + "\n"
}


#[tauri::command]
fn rename_prism_instance(instance_id: String, name: String) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() || clean.len() > 48 || clean.chars().any(|c| c.is_control() || c == '=') { return Err("Profile name must be 1–48 characters and cannot contain control characters or '='.".into()); }
    let instance = safe_instance_dir(&instance_id)?;
    let config = instance.join("instance.cfg");
    let original = fs::read_to_string(&config).map_err(|e| format!("Could not read profile config: {e}"))?;
    let safe_name = clean.replace('\\', " ");
    let updated = set_ini_general_value(&original, "name", &safe_name);
    fs::write(&config, updated).map_err(|e| format!("Could not save profile name: {e}"))?;
    append_log("INFO", &format!("Renamed Prism profile {instance_id} to '{safe_name}'"));
    Ok(format!("Profile renamed to '{safe_name}'."))
}

#[tauri::command]
fn open_prism_instance_folder(instance_id: String) -> Result<(), String> {
    let instance = safe_instance_dir(&instance_id)?;
    Command::new("xdg-open").arg(&instance).spawn().map(|_| ()).map_err(|e| format!("Could not open profile folder: {e}"))
}

#[tauri::command]
fn configure_prism_auto_close() -> Result<String, String> {
    let config = prism_data_dir()?.join("prismlauncher.cfg");
    let original = fs::read_to_string(&config)
        .map_err(|e| format!("Could not read Prism settings at {}: {e}", config.display()))?;
    let updated = set_ini_general_value(&original, "CloseAfterLaunch", "true");
    let updated = set_ini_general_value(&updated, "QuitAfterGameStop", "true");
    if updated == original { return Ok("Prism already uses the seamless close-after-launch settings.".into()); }
    let backup_dir = home_dir()?.join(".local/state/nova/backups");
    fs::create_dir_all(&backup_dir).map_err(|e| format!("Could not create NOVA backup folder: {e}"))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let backup = backup_dir.join(format!("prismlauncher-{stamp}.cfg.bak"));
    fs::copy(&config, &backup).map_err(|e| format!("Could not back up Prism settings: {e}"))?;
    fs::write(&config, updated).map_err(|e| format!("Could not update Prism settings: {e}"))?;
    append_log("INFO", &format!("Enabled Prism close-after-launch settings; backup at {}", backup.display()));
    Ok(format!("Enabled Prism's built-in close-after-launch options. Backup: {}", backup.display()))
}

#[tauri::command]
fn get_minecraft_versions() -> Result<Vec<String>, String> {
    let text = fetch_text("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Minecraft version manifest: {e}"))?;
    let versions = data["versions"].as_array().ok_or_else(|| "Minecraft version list was missing.".to_string())?;
    let result: Vec<String> = versions.iter().filter(|v| v["type"].as_str() == Some("release"))
        .filter_map(|v| v["id"].as_str().map(str::to_string)).take(120).collect();
    if result.is_empty() { return Err("No Minecraft releases were returned.".into()); }
    Ok(result)
}

fn xml_versions(xml: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        rest = &rest[start + 9..];
        if let Some(end) = rest.find("</version>") {
            let value = rest[..end].trim();
            if !value.is_empty() { values.push(value.to_string()); }
            rest = &rest[end + 10..];
        } else { break; }
    }
    values
}

fn prism_component_versions(uid: &str, minecraft_version: &str) -> Result<Vec<String>, String> {
    let url = format!("https://meta.prismlauncher.org/v1/{uid}/index.json");
    let text = fetch_text(&url)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Prism {uid} metadata: {e}"))?;
    let versions = data["versions"].as_array().ok_or_else(|| format!("Prism metadata for {uid} has no versions list."))?;
    let mut result = Vec::new();
    for item in versions {
        let compatible = item["requires"].as_array().map(|requirements| requirements.iter().any(|requirement| {
            requirement["uid"].as_str() == Some("net.minecraft")
                && requirement["equals"].as_str() == Some(minecraft_version)
        })).unwrap_or(false);
        if compatible {
            if let Some(version) = item["version"].as_str() { result.push(version.to_string()); }
        }
    }
    Ok(result)
}

#[tauri::command]
fn get_loader_versions(loader: String, minecraft_version: String) -> Result<Vec<String>, String> {
    if !valid_version(&minecraft_version) { return Err("Invalid Minecraft version.".into()); }
    let kind = loader.to_lowercase();
    let (mut result, reverse) = match kind.as_str() {
        "fabric" => {
            let url = format!("https://meta.fabricmc.net/v2/versions/loader/{minecraft_version}");
            let text = fetch_text(&url)?;
            let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Fabric metadata: {e}"))?;
            let list = data.as_array().ok_or_else(|| "Fabric metadata did not contain a version list.".to_string())?;
            (list.iter().filter_map(|v| v["loader"]["version"].as_str().map(str::to_string)).collect(), false)
        }
        "quilt" => {
            let url = format!("https://meta.quiltmc.org/v3/versions/loader/{minecraft_version}");
            let text = fetch_text(&url)?;
            let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Quilt metadata: {e}"))?;
            let list = data.as_array().ok_or_else(|| "Quilt metadata did not contain a version list.".to_string())?;
            (list.iter().filter_map(|v| v["loader"]["version"].as_str().map(str::to_string)).collect(), false)
        }
        "forge" => {
            if let Ok(versions) = prism_component_versions("net.minecraftforge", &minecraft_version) {
                if !versions.is_empty() { (versions, false) }
                else {
                    let xml = fetch_text("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
                    (xml_versions(&xml).into_iter().filter_map(|v| v.strip_prefix(&format!("{minecraft_version}-")).map(str::to_string)).collect(), true)
                }
            } else {
                let xml = fetch_text("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
                (xml_versions(&xml).into_iter().filter_map(|v| v.strip_prefix(&format!("{minecraft_version}-")).map(str::to_string)).collect(), true)
            }
        }
        "neoforge" => (prism_component_versions("net.neoforged", &minecraft_version)?, false),
        _ => return Err(format!("Unsupported mod loader: {loader}")),
    };
    if reverse { result.reverse(); }
    result.dedup();
    result.truncate(80);
    Ok(result)
}

#[tauri::command]
fn create_prism_profile(name: String, minecraft_version: String, loader: String, loader_version: String) -> Result<String, String> {
    let clean_name = name.trim();
    if clean_name.is_empty() || clean_name.len() > 48 || clean_name.chars().any(|c| matches!(c, '\n' | '\r' | '\0')) {
        return Err("Profile name must be 1–48 characters and cannot contain line breaks.".into());
    }
    if !valid_version(&minecraft_version) { return Err("Choose a valid Minecraft release.".into()); }
    let kind = loader.to_lowercase();
    let component_uid = match kind.as_str() { "vanilla" => None, "fabric" => Some("net.fabricmc.fabric-loader"), "forge" => Some("net.minecraftforge"), "neoforge" => Some("net.neoforged"), "quilt" => Some("org.quiltmc.quilt-loader"), _ => return Err("Unsupported mod loader selected.".into()) };
    if component_uid.is_some() && !valid_version(&loader_version) { return Err("Choose a compatible mod-loader version.".into()); }
    if kind == "forge" && !valid_version(&loader_version) { return Err("Choose a compatible Forge build.".into()); }

    let instances_dir = prism_data_dir()?.join("instances");
    fs::create_dir_all(&instances_dir).map_err(|e| format!("Cannot access Prism instances: {e}"))?;
    let mut base_id: String = clean_name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else if c.is_whitespace() || c == '-' || c == '_' { '-' } else { '-' }).collect();
    while base_id.contains("--") { base_id = base_id.replace("--", "-"); }
    let base_id = base_id.trim_matches('-').to_string();
    let base_id = if base_id.is_empty() { "nova-profile".to_string() } else { base_id };
    let mut id = base_id.clone();
    let mut suffix = 2;
    while instances_dir.join(&id).exists() { id = format!("{base_id}-{suffix}"); suffix += 1; }

    let instance_dir = instances_dir.join(&id);
    fs::create_dir(&instance_dir).map_err(|e| format!("Could not create Prism instance directory: {e}"))?;
    let create_result = (|| -> Result<(), String> {
        let minecraft_dir = instance_dir.join("minecraft");
        for folder in ["mods", "saves", "logs", "resourcepacks", "shaderpacks", "screenshots", "config"] {
            fs::create_dir_all(minecraft_dir.join(folder)).map_err(|e| format!("Could not prepare {folder} folder: {e}"))?;
        }
        let cfg = format!("[General]\nConfigVersion=1.2\nInstanceType=OneSix\niconKey=default\nname={}\n", clean_name.replace('\\', " ").replace('=', "-"));
        fs::write(instance_dir.join("instance.cfg"), cfg).map_err(|e| format!("Could not write instance.cfg: {e}"))?;
        let mut components = vec![json!({"uid":"net.minecraft", "version":minecraft_version.clone(), "important":true})];
        if let Some(uid) = component_uid { components.push(json!({"uid":uid, "version":loader_version.clone(), "important":false})); }
        let manifest = json!({"formatVersion":1, "components":components});
        let manifest_text = serde_json::to_string_pretty(&manifest).map_err(|e| format!("Could not build instance manifest: {e}"))?;
        fs::write(instance_dir.join("mmc-pack.json"), manifest_text + "\n").map_err(|e| format!("Could not write mmc-pack.json: {e}"))?;
        Ok(())
    })();
    if let Err(error) = create_result { let _ = fs::remove_dir_all(&instance_dir); return Err(error); }
    append_log("INFO", &format!("Created Prism profile '{clean_name}' ({minecraft_version}, {kind} {loader_version}) as {id}"));
    Ok(format!("Created '{clean_name}' in your Prism library with Minecraft {minecraft_version} and {}.", if kind == "vanilla" { "Vanilla".to_string() } else { format!("{} {loader_version}", match kind.as_str() { "fabric"=>"Fabric", "forge"=>"Forge", "neoforge"=>"NeoForge", "quilt"=>"Quilt", _=>"Loader" }) }))
}

fn mods_dir_for(instance_dir: &Path) -> PathBuf {
    let current = instance_dir.join("minecraft/mods");
    let legacy = instance_dir.join(".minecraft/mods");
    if current.is_dir() { current } else if legacy.is_dir() { legacy } else { current }
}
fn display_mod_name(filename: &str) -> String {
    filename.strip_suffix(".disabled").unwrap_or(filename).strip_suffix(".jar").unwrap_or(filename).replace('_', " ").replace('-', " ")
}
#[derive(Debug, Clone, Serialize)]
struct ModrinthHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
}

fn instance_game_loader(instance_id: &str) -> Result<(String, String), String> {
    let instance = safe_instance_dir(instance_id)?;
    let manifest_path = instance.join("mmc-pack.json");
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Could not read the profile's mmc-pack.json: {e}"))?;
    let manifest: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("Could not parse the profile's component manifest: {e}"))?;
    let components = manifest["components"].as_array()
        .ok_or_else(|| "This profile has no Prism component list. Recreate it in NOVA or select another profile.".to_string())?;
    let mut game_version = None;
    let mut loader = "vanilla".to_string();
    for component in components {
        let uid = component["uid"].as_str().unwrap_or_default();
        let version = component["version"].as_str().unwrap_or_default();
        if uid == "net.minecraft" { game_version = Some(version.to_string()); }
        else if uid == "net.fabricmc.fabric-loader" { loader = "fabric".into(); }
        else if uid == "net.minecraftforge" { loader = "forge".into(); }
        else if uid == "net.neoforged" { loader = "neoforge".into(); }
        else if uid == "org.quiltmc.quilt-loader" { loader = "quilt".into(); }
    }
    let game_version = game_version.ok_or_else(|| "Could not determine the Minecraft version for this profile.".to_string())?;
    if loader == "vanilla" {
        return Err("This profile uses Vanilla. Create or select a Fabric, Forge, NeoForge or Quilt profile to install mods.".into());
    }
    Ok((game_version, loader))
}

fn modrinth_get(path: &str, params: &[(&str, String)]) -> Result<String, String> {
    let url = format!("https://api.modrinth.com/v2{path}");
    let mut command = Command::new("curl");
    command.args([
        "--fail", "--silent", "--show-error", "--location",
        "--connect-timeout", "10", "--max-time", "45",
        "--proto", "=https", "--proto-redir", "=https",
        "--user-agent", "NOVA/0.9.0 (desktop Minecraft content manager)",
        "--get",
    ]);
    for (key, value) in params {
        command.arg("--data-urlencode").arg(format!("{key}={value}"));
    }
    let output = command.arg(&url).output()
        .map_err(|e| format!("Could not run curl for Modrinth: {e}"))?;
    if !output.status.success() {
        return Err(format!("Modrinth request failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("Modrinth returned invalid UTF-8: {e}"))
}

fn valid_modrinth_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[tauri::command]
fn search_modrinth_mods(instance_id: String, query: String) -> Result<Vec<ModrinthHit>, String> {
    let (game_version, loader) = instance_game_loader(&instance_id)?;
    let query = query.trim();
    if query.len() > 100 { return Err("Search text is too long (maximum 100 characters).".into()); }
    let facets = json!([
        ["project_type:mod"],
        [format!("categories:{loader}")],
        [format!("versions:{game_version}")]
    ]).to_string();
    let mut params = vec![
        ("facets", facets),
        ("limit", "24".to_string()),
        ("index", "downloads".to_string()),
    ];
    if !query.is_empty() { params.push(("query", query.to_string())); }
    let text = modrinth_get("/search", &params)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Modrinth search results: {e}"))?;
    let hits = data["hits"].as_array().ok_or_else(|| "Modrinth returned no results list.".to_string())?;
    let mut result = Vec::new();
    for hit in hits {
        let Some(project_id) = hit["project_id"].as_str() else { continue; };
        let Some(title) = hit["title"].as_str() else { continue; };
        result.push(ModrinthHit {
            project_id: project_id.to_string(),
            slug: hit["slug"].as_str().unwrap_or_default().to_string(),
            title: title.to_string(),
            description: hit["description"].as_str().unwrap_or_default().to_string(),
            author: hit["author"].as_str().unwrap_or("Unknown author").to_string(),
            downloads: hit["downloads"].as_u64().unwrap_or(0),
        });
    }
    Ok(result)
}

fn compatible_project_version(project_id: &str, game_version: &str, loader: &str) -> Result<Value, String> {
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let loaders = json!([loader]).to_string();
    let game_versions = json!([game_version]).to_string();
    let params = vec![
        ("loaders", loaders),
        ("game_versions", game_versions),
        ("include_changelog", "false".to_string()),
    ];
    let text = modrinth_get(&format!("/project/{project_id}/version"), &params)?;
    let versions: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse compatible versions: {e}"))?;
    let versions = versions.as_array().ok_or_else(|| "Modrinth returned an invalid version list.".to_string())?;
    versions.iter().find(|v| v["version_type"].as_str() == Some("release"))
        .or_else(|| versions.first())
        .cloned()
        .ok_or_else(|| format!("No version of {project_id} supports Minecraft {game_version} with {loader}."))
}

fn download_modrinth_file(version: &Value, mods_dir: &Path) -> Result<String, String> {
    let files = version["files"].as_array().ok_or_else(|| "This Modrinth version has no downloadable files.".to_string())?;
    let selected = files.iter().find(|file| {
        file["primary"].as_bool() == Some(true) && file["filename"].as_str().unwrap_or_default().to_ascii_lowercase().ends_with(".jar")
    }).or_else(|| files.iter().find(|file| file["filename"].as_str().unwrap_or_default().to_ascii_lowercase().ends_with(".jar")))
      .ok_or_else(|| "No .jar file was provided for this mod version.".to_string())?;
    let filename = selected["filename"].as_str().ok_or_else(|| "Modrinth file has no filename.".to_string())?;
    let basename = Path::new(filename).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if basename != filename || !filename.to_ascii_lowercase().ends_with(".jar") || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) {
        return Err("Modrinth returned an unsafe file name; download was blocked.".into());
    }
    let url = selected["url"].as_str().ok_or_else(|| "Modrinth file has no download URL.".to_string())?;
    let hashes = &selected["hashes"];
    fs::create_dir_all(mods_dir).map_err(|e| format!("Could not create mods folder: {e}"))?;
    let destination = mods_dir.join(filename);
    download_to_destination(url, &destination, selected["size"].as_u64(), hashes["sha1"].as_str(), hashes["sha512"].as_str())?;
    let mut signature = [0u8; 2];
    let mut file = fs::File::open(&destination).map_err(|e| format!("Could not verify the downloaded JAR: {e}"))?;
    file.read_exact(&mut signature).map_err(|e| format!("Downloaded JAR is incomplete: {e}"))?;
    if signature != *b"PK" { return Err("The downloaded file is not a valid JAR archive.".into()); }
    Ok(format!("Downloaded {filename}"))
}
struct ModrinthInstallContext {
    mods_dir: PathBuf,
    game_version: String,
    loader: String,
    seen_projects: HashSet<String>,
    seen_versions: HashSet<String>,
    installed: Vec<String>,
}

fn install_modrinth_version(version: Value, ctx: &mut ModrinthInstallContext, depth: usize) -> Result<(), String> {
    if depth > 8 { return Err("Mod dependencies were nested too deeply; installation stopped for safety.".into()); }
    let version_id = version["id"].as_str().unwrap_or_default().to_string();
    if !version_id.is_empty() && !ctx.seen_versions.insert(version_id) { return Ok(()); }
    let dependencies = version["dependencies"].as_array().cloned().unwrap_or_default();
    for dependency in dependencies {
        if dependency["dependency_type"].as_str() != Some("required") { continue; }
        if let Some(version_id) = dependency["version_id"].as_str() {
            if valid_modrinth_id(version_id) {
                let text = modrinth_get(&format!("/version/{version_id}"), &[])?;
                let pinned: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse a required dependency version: {e}"))?;
                let game_ok = pinned["game_versions"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(ctx.game_version.as_str()))).unwrap_or(false);
                let loader_ok = pinned["loaders"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(ctx.loader.as_str()))).unwrap_or(false);
                if game_ok && loader_ok { install_modrinth_version(pinned, ctx, depth + 1)?; }
                else { return Err("A required Modrinth dependency is not compatible with this profile.".into()); }
            }
        } else if let Some(project_id) = dependency["project_id"].as_str() {
            install_modrinth_project(project_id, ctx, depth + 1)?;
        }
    }
    let outcome = download_modrinth_file(&version, &ctx.mods_dir)?;
    ctx.installed.push(outcome);
    Ok(())
}

fn install_modrinth_project(project_id: &str, ctx: &mut ModrinthInstallContext, depth: usize) -> Result<(), String> {
    if depth > 8 { return Err("Mod dependencies were nested too deeply; installation stopped for safety.".into()); }
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth dependency project ID.".into()); }
    if !ctx.seen_projects.insert(project_id.to_string()) { return Ok(()); }
    if ctx.seen_projects.len() > 32 { return Err("This mod has too many required dependencies; installation stopped.".into()); }
    let version = compatible_project_version(project_id, &ctx.game_version, &ctx.loader)?;
    install_modrinth_version(version, ctx, depth)
}

#[tauri::command]
fn install_modrinth_mod(instance_id: String, project_id: String) -> Result<String, String> {
    if !valid_modrinth_id(&project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let (game_version, loader) = instance_game_loader(&instance_id)?;
    let instance = safe_instance_dir(&instance_id)?;
    let mods_dir = mods_dir_for(&instance);
    let mut context = ModrinthInstallContext {
        mods_dir,
        game_version: game_version.clone(),
        loader: loader.clone(),
        seen_projects: HashSet::new(),
        seen_versions: HashSet::new(),
        installed: Vec::new(),
    };
    install_modrinth_project(&project_id, &mut context, 0)?;
    append_log("INFO", &format!("Installed Modrinth project {project_id} into {instance_id} ({game_version}, {loader})"));
    let file_count = context.installed.len();
    Ok(format!("Installed {file_count} mod/dependency file(s) into the selected profile. Switch to Installed to review them."))
}


#[derive(Debug, Clone, Serialize)]
struct CatalogHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
    icon_url: String,
}

fn instance_game_details(instance_id: &str) -> Result<(String, String), String> {
    let instance = safe_instance_dir(instance_id)?;
    let manifest_text = fs::read_to_string(instance.join("mmc-pack.json"))
        .map_err(|e| format!("Could not read this profile's component manifest: {e}"))?;
    let manifest: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("Could not parse this profile's component manifest: {e}"))?;
    let components = manifest["components"].as_array()
        .ok_or_else(|| "This profile has no Prism component list.".to_string())?;
    let mut game = None;
    let mut loader = "vanilla".to_string();
    for component in components {
        let uid = component["uid"].as_str().unwrap_or_default();
        if uid == "net.minecraft" {
            game = component["version"].as_str().map(str::to_string);
        } else if uid == "net.fabricmc.fabric-loader" { loader = "fabric".into(); }
        else if uid == "net.minecraftforge" { loader = "forge".into(); }
        else if uid == "net.neoforged" { loader = "neoforge".into(); }
        else if uid == "org.quiltmc.quilt-loader" { loader = "quilt".into(); }
    }
    Ok((game.ok_or_else(|| "Could not determine this profile's Minecraft version.".to_string())?, loader))
}

fn valid_content_type(value: &str) -> bool {
    matches!(value, "mod" | "shader" | "resourcepack" | "datapack" | "modpack" | "world")
}

fn content_game_dir(instance_dir: &Path) -> PathBuf {
    let modern = instance_dir.join("minecraft");
    let legacy = instance_dir.join(".minecraft");
    if modern.is_dir() || !legacy.is_dir() { modern } else { legacy }
}

#[tauri::command]
fn search_modrinth_catalog(instance_id: String, query: String, content_type: String) -> Result<Vec<CatalogHit>, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported catalogue category.".into()); }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" {
        return Err("Mods need a mod loader. Create or select a Fabric, Forge, NeoForge or Quilt profile first.".into());
    }
    let q = query.trim();
    if q.len() > 100 { return Err("Search text is too long (maximum 100 characters).".into()); }
    let type_facet = if content_type == "datapack" { "all_project_types:datapack" } else { match content_type.as_str() {
        "mod" => "project_type:mod", "shader" => "project_type:shader", "resourcepack" => "project_type:resourcepack", "modpack" => "project_type:modpack", _ => return Err("Unsupported catalogue category.".into())
    }};
    let mut facets = vec![vec![type_facet.to_string()], vec![format!("versions:{game_version}")]];
    if content_type == "mod" { facets.insert(1, vec![format!("categories:{loader}")]); }
    let mut params = vec![
        ("facets", serde_json::to_string(&facets).map_err(|e| e.to_string())?),
        ("limit", "48".to_string()),
        ("index", "downloads".to_string()),
    ];
    if !q.is_empty() { params.push(("query", q.to_string())); }
    let text = modrinth_get("/search", &params)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Modrinth catalogue results: {e}"))?;
    let hits = data["hits"].as_array().ok_or_else(|| "Modrinth returned no results list.".to_string())?;
    let mut results = Vec::new();
    for hit in hits {
        let Some(project_id) = hit["project_id"].as_str() else { continue; };
        let Some(title) = hit["title"].as_str() else { continue; };
        results.push(CatalogHit {
            project_id: project_id.to_string(),
            slug: hit["slug"].as_str().unwrap_or_default().to_string(),
            title: title.to_string(),
            description: hit["description"].as_str().unwrap_or_default().to_string(),
            author: hit["author"].as_str().unwrap_or("Unknown author").to_string(),
            downloads: hit["downloads"].as_u64().unwrap_or(0),
            icon_url: hit["icon_url"].as_str().unwrap_or_default().to_string(),
        });
    }
    append_log("INFO", &format!("Searched Modrinth {content_type} catalogue for {game_version} ({loader})"));
    Ok(results)
}


// NOVA 0.8 — CurseForge uses its official API. A key must be obtained/approved by CurseForge.
fn curseforge_key_path() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".config/nova/curseforge_api_key"))
}

fn read_curseforge_api_key() -> Result<String, String> {
    let path = curseforge_key_path()?;
    let key = fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "CurseForge API access is not configured. Add an approved API key in NOVA Settings → CurseForge.".to_string()
        } else { format!("Could not read the local CurseForge key: {e}") }
    })?;
    let key = key.trim().to_string();
    if key.len() < 16 || key.len() > 512 || key.chars().any(|c| c.is_control()) {
        return Err("The stored CurseForge API key is invalid. Replace it in NOVA Settings.".into());
    }
    Ok(key)
}

#[tauri::command]
fn get_curseforge_api_key_status() -> Result<bool, String> {
    let path = curseforge_key_path()?;
    if !path.is_file() { return Ok(false); }
    let key = fs::read_to_string(path).unwrap_or_default();
    Ok(key.trim().len() >= 16)
}

#[tauri::command]
fn save_curseforge_api_key(api_key: String) -> Result<String, String> {
    let key = api_key.trim();
    if key.len() < 16 || key.len() > 512 || key.chars().any(|c| c.is_control()) {
        return Err("The API key format is invalid. Paste the approved key without spaces or line breaks.".into());
    }
    let path = curseforge_key_path()?;
    let parent = path.parent().ok_or_else(|| "Could not determine NOVA config folder.".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Could not create NOVA config folder: {e}"))?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(|e| format!("Could not secure NOVA config folder: {e}"))?;
    let temporary = parent.join(format!(".curseforge_api_key.{}.tmp", std::process::id()));
    fs::write(&temporary, key).map_err(|e| format!("Could not write CurseForge key: {e}"))?;
    fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)).map_err(|e| format!("Could not secure CurseForge key: {e}"))?;
    fs::rename(&temporary, &path).map_err(|e| { let _ = fs::remove_file(&temporary); format!("Could not save CurseForge key: {e}") })?;
    append_log("INFO", "Saved CurseForge API key to the local protected NOVA config (secret omitted)");
    Ok("CurseForge API key saved locally with owner-only permissions. NOVA will validate it on the next search.".into())
}

fn curl_config_escape(value: &str) -> String { value.replace('\\', "\\\\").replace('"', "\\\"") }

fn curseforge_request(path: &str, params: &[(&str, String)]) -> Result<Value, String> {
    if !path.starts_with('/') || path.contains("..") || path.chars().any(|c| matches!(c, '\r' | '\n')) { return Err("Invalid CurseForge API path.".into()); }
    let key = read_curseforge_api_key()?;
    let url = format!("https://api.curseforge.com/v1{path}");
    let mut command = Command::new("curl");
    command.args(["--fail", "--silent", "--show-error", "--location", "--connect-timeout", "10", "--max-time", "50", "--proto", "=https", "--proto-redir", "=https", "--user-agent", "NOVA/0.9.0 (desktop Minecraft content manager)", "--get"]);
    for (name, value) in params { command.arg("--data-urlencode").arg(format!("{name}={value}")); }
    command.arg("--config").arg("-").arg(&url);
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("Could not start CurseForge request: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let escaped = curl_config_escape(&key);
        stdin.write_all(format!("header = \"Accept: application/json\"\nheader = \"x-api-key: {escaped}\"\n").as_bytes())
            .map_err(|e| format!("Could not pass CurseForge authentication securely: {e}"))?;
    }
    let output = child.wait_with_output().map_err(|e| format!("Could not read CurseForge response: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let low = stderr.to_ascii_lowercase();
        if low.contains("401") || low.contains("unauthorized") { return Err("CurseForge rejected the API key (401). Check that the key is approved for third-party launcher access.".into()); }
        if low.contains("403") || low.contains("forbidden") { return Err("CurseForge denied this API request (403). The key may not have the required third-party access.".into()); }
        return Err(format!("CurseForge request failed: {}", stderr.trim()));
    }
    let json: Value = serde_json::from_slice(&output.stdout).map_err(|e| format!("Could not parse CurseForge response: {e}"))?;
    if !json["data"].is_array() && json["data"].is_null() {
        let message = json["message"].as_str().unwrap_or("unknown API response");
        return Err(format!("CurseForge returned no data: {message}"));
    }
    Ok(json)
}

fn curseforge_class_and_category(content_type: &str) -> Result<(i64, Option<i64>), String> {
    let response = curseforge_request("/categories", &[("gameId", "432".to_string())])?;
    let list = response["data"].as_array().ok_or_else(|| "CurseForge category list is unavailable.".to_string())?;
    let norm = |v: &Value| format!("{} {}", v["slug"].as_str().unwrap_or_default().to_ascii_lowercase(), v["name"].as_str().unwrap_or_default().to_ascii_lowercase());
    let match_category = |text: &str| -> bool {
        let aliases: &[&str] = match content_type {
            "mod" => &["mc-mods", "minecraft-mods"],
            "modpack" => &["modpacks", "mod-packs"],
            "world" => &["worlds", "world"],
            "resourcepack" => &["texture-packs", "resource-packs", "resourcepacks", "texture packs"],
            "shader" => &["shaders", "shader-packs", "shader packs"],
            "datapack" => &["data-packs", "datapacks", "data packs"],
            _ => &[],
        };
        aliases.iter().any(|alias| text.contains(alias))
            || (content_type == "mod" && (text.ends_with(" mods") || text.starts_with("mods ")))
            || (content_type == "modpack" && text.contains("modpack"))
            || (content_type == "world" && text.ends_with(" worlds"))
            || (content_type == "shader" && text.contains("shader"))
            || (content_type == "resourcepack" && (text.contains("texture pack") || text.contains("resource pack")))
            || (content_type == "datapack" && text.contains("data pack"))
    };
    // Prefer a top-level class for the content type; otherwise use the matching subcategory plus its class ID.
    if let Some(class) = list.iter().find(|c| c["isClass"].as_bool() == Some(true) && match_category(&norm(c))) {
        let id = class["id"].as_i64().or_else(|| class["classId"].as_i64()).ok_or_else(|| "CurseForge class has no numeric ID.".to_string())?;
        return Ok((id, None));
    }
    if let Some(category) = list.iter().find(|c| c["isClass"].as_bool() != Some(true) && match_category(&norm(c))) {
        let class_id = category["classId"].as_i64().or_else(|| category["parentCategoryId"].as_i64()).ok_or_else(|| "CurseForge category has no parent class ID.".to_string())?;
        let category_id = category["id"].as_i64().ok_or_else(|| "CurseForge category has no numeric ID.".to_string())?;
        return Ok((class_id, Some(category_id)));
    }
    Err(format!("CurseForge does not expose a matching '{}' category for Minecraft through this API key.", content_type))
}

fn curseforge_loader_type(loader: &str) -> &'static str {
    match loader { "forge" => "1", "fabric" => "4", "quilt" => "5", "neoforge" => "6", _ => "0" }
}

#[tauri::command]
fn search_curseforge_catalog(instance_id: String, query: String, content_type: String) -> Result<Vec<CatalogHit>, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported CurseForge category.".into()); }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" { return Err("Mods require Fabric, Forge, NeoForge or Quilt. This selected profile is Vanilla.".into()); }
    let q = query.trim();
    if q.len() > 100 { return Err("Search text is too long (maximum 100 characters).".into()); }
    let (class_id, category_id) = curseforge_class_and_category(&content_type)?;
    let mut params = vec![
        ("gameId", "432".to_string()), ("classId", class_id.to_string()),
        ("sortField", "2".to_string()), ("sortOrder", "desc".to_string()),
        ("pageSize", "24".to_string()), ("index", "0".to_string()),
    ];
    if let Some(category) = category_id { params.push(("categoryId", category.to_string())); }
    if content_type == "mod" {
        params.push(("gameVersion", game_version.clone()));
        params.push(("modLoaderType", curseforge_loader_type(&loader).to_string()));
    } else if matches!(content_type.as_str(), "shader" | "resourcepack" | "datapack" | "world" | "modpack") {
        params.push(("gameVersion", game_version.clone()));
    }
    if !q.is_empty() { params.push(("searchFilter", q.to_string())); }
    let response = curseforge_request("/mods/search", &params)?;
    let list = response["data"].as_array().ok_or_else(|| "CurseForge returned no search results.".to_string())?;
    let mut result = Vec::new();
    for item in list {
        let Some(id) = item["id"].as_i64() else { continue; };
        let Some(title) = item["name"].as_str() else { continue; };
        let author = item["authors"].as_array().and_then(|a| a.first()).and_then(|a| a["name"].as_str()).unwrap_or("CurseForge author");
        result.push(CatalogHit {
            project_id: id.to_string(),
            slug: item["slug"].as_str().unwrap_or_default().to_string(),
            title: title.to_string(),
            description: item["summary"].as_str().unwrap_or_default().to_string(),
            author: author.to_string(),
            downloads: item["downloadCount"].as_u64().unwrap_or(0),
            icon_url: item["logo"]["thumbnailUrl"].as_str().unwrap_or_default().to_string(),
        });
    }
    append_log("INFO", &format!("Searched CurseForge {content_type} catalogue for Minecraft {game_version} ({loader})"));
    Ok(result)
}

fn valid_curseforge_download_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false; };
    if !scheme.eq_ignore_ascii_case("https") { return false; }
    let authority = rest.split('/').next().unwrap_or_default().to_ascii_lowercase();
    !authority.is_empty() && !authority.contains('@') && !authority.contains(':')
        && (authority == "edge.forgecdn.net" || authority.ends_with(".forgecdn.net") || authority.ends_with(".curseforge.com"))
}

fn download_curseforge_file(url: &str, destination: &Path, expected_size: Option<u64>, expected_sha1: Option<&str>) -> Result<(), String> {
    if !valid_curseforge_download_url(url) { return Err("CurseForge file URL was rejected because it is not an allowed HTTPS CurseForge CDN host.".into()); }
    if let Some(parent) = destination.parent() { fs::create_dir_all(parent).map_err(|e| format!("Could not create install folder: {e}"))?; }
    if destination.exists() {
        if verify_file(destination, expected_size, expected_sha1, None).is_ok() { return Ok(()); }
        return Err(format!("A different file named '{}' already exists. It was left untouched.", destination.file_name().and_then(|n| n.to_str()).unwrap_or("download")));
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let file_name = destination.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let temporary = destination.with_file_name(format!(".{file_name}.{}.{}.part", std::process::id(), nonce));
    let max_bytes = expected_size.filter(|size| *size > 0).unwrap_or(2 * 1024 * 1024 * 1024).min(2 * 1024 * 1024 * 1024);
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", "--retry", "2", "--connect-timeout", "12", "--max-time", "300", "--max-filesize"])
        .arg(max_bytes.to_string())
        .args(["--proto", "=https", "--proto-redir", "=https", "--user-agent", "NOVA/0.9.0 (CurseForge client)", "--output"])
        .arg(&temporary).args(["--write-out", "\nNOVA_EFFECTIVE_URL:%{url_effective}"]).arg(url).output()
        .map_err(|e| format!("Could not start CurseForge download: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&temporary);
        return Err(format!("CurseForge CDN download failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let final_url = String::from_utf8_lossy(&output.stdout);
    let final_url = final_url.rsplit("NOVA_EFFECTIVE_URL:").next().unwrap_or_default().trim();
    if !valid_curseforge_download_url(final_url) {
        let _ = fs::remove_file(&temporary);
        return Err("CurseForge download blocked: final redirect target is not an approved HTTPS CurseForge CDN host.".into());
    }
    if let Err(error) = verify_file(&temporary, expected_size, expected_sha1, None) { let _ = fs::remove_file(&temporary); return Err(error); }
    fs::rename(&temporary, destination).map_err(|e| { let _ = fs::remove_file(&temporary); format!("Could not finalize CurseForge file: {e}") })?;
    Ok(())
}

fn curseforge_file_download_info(mod_id: u32, file: &Value) -> Result<(String, String, Option<u64>, Option<String>), String> {
    let file_name = file["fileName"].as_str().ok_or_else(|| "CurseForge file has no filename.".to_string())?.to_string();
    if file_name.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || file_name == "." || file_name == ".." {
        return Err("CurseForge returned an unsafe filename; the download was blocked.".into());
    }
    let mut url = file["downloadUrl"].as_str().unwrap_or_default().to_string();
    if url.is_empty() {
        let file_id = file["id"].as_i64().ok_or_else(|| "CurseForge file has no numeric file ID.".to_string())?;
        let response = curseforge_request(&format!("/mods/{mod_id}/files/{file_id}/download-url"), &[])?;
        url = response["data"].as_str().unwrap_or_default().to_string();
    }
    if !valid_curseforge_download_url(&url) { return Err("CurseForge did not return an allowed HTTPS file URL.".into()); }
    let size = file["fileLength"].as_u64();
    let sha1 = file["hashes"].as_array().and_then(|a| a.iter().find(|h| h["algo"].as_i64() == Some(1))).and_then(|h| h["value"].as_str()).map(str::to_string);
    Ok((file_name, url, size, sha1))
}

fn find_curseforge_compatible_mod_file(mod_id: u32, game_version: &str, loader: &str) -> Result<Value, String> {
    let params = [
        ("pageSize", "50".to_string()),
        ("index", "0".to_string()),
        ("gameVersion", game_version.to_string()),
        ("modLoaderType", curseforge_loader_type(loader).to_string()),
    ];
    let response = curseforge_request(&format!("/mods/{mod_id}/files"), &params)?;
    let files = response["data"].as_array().ok_or_else(|| format!("CurseForge returned no files for required dependency {mod_id}."))?;
    files.iter().find(|file| {
        file["isAvailable"].as_bool().unwrap_or(true)
            && file["fileName"].as_str().map(|n| n.to_ascii_lowercase().ends_with(".jar")).unwrap_or(false)
            && file["gameVersions"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(game_version))).unwrap_or(false)
    }).cloned().ok_or_else(|| format!("No compatible CurseForge file found for required dependency {mod_id} ({game_version}, {loader})."))
}

fn install_curseforge_required_dependencies(
    mod_id: u32,
    game_version: &str,
    loader: &str,
    mods_dir: &Path,
    visited: &mut HashSet<u32>,
    depth: usize,
) -> Result<usize, String> {
    if depth > 8 { return Err("CurseForge dependency chain is too deep; installation was stopped safely.".into()); }
    if !visited.insert(mod_id) { return Ok(0); }
    if visited.len() > 32 { return Err("CurseForge mod has more than 32 required dependencies; installation was stopped safely.".into()); }
    let file = find_curseforge_compatible_mod_file(mod_id, game_version, loader)?;
    let mut installed = 0usize;
    if let Some(dependencies) = file["dependencies"].as_array() {
        for dependency in dependencies.iter().filter(|d| d["relationType"].as_i64() == Some(3)) {
            let required_id = dependency["modId"].as_u64().and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| format!("CurseForge returned an invalid required dependency for mod {mod_id}."))?;
            installed += install_curseforge_required_dependencies(required_id, game_version, loader, mods_dir, visited, depth + 1)?;
        }
    }
    let (name, url, size, sha1) = curseforge_file_download_info(mod_id, &file)?;
    download_curseforge_file(&url, &mods_dir.join(name), size, sha1.as_deref())?;
    Ok(installed + 1)
}

fn copy_curseforge_overrides(
    archive: &mut ZipArchive<fs::File>,
    prefix: &str,
    minecraft_dir: &Path,
    total_bytes: &mut u64,
) -> Result<(), String> {
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| format!("Could not inspect CurseForge modpack entry: {e}"))?;
        let entry_name = entry.name().to_string();
        if !entry_name.starts_with(prefix) || entry.is_dir() { continue; }
        if entry.unix_mode().map(|mode| mode & 0o170000 == 0o120000).unwrap_or(false) {
            return Err("CurseForge modpack contains a symbolic link; extraction was blocked.".into());
        }
        if entry.size() > 1024 * 1024 * 1024 {
            return Err("A CurseForge override file exceeds the 1 GiB safety limit.".into());
        }
        *total_bytes = total_bytes.saturating_add(entry.size());
        if *total_bytes > 3 * 1024 * 1024 * 1024 {
            return Err("CurseForge overrides exceed the 3 GiB extraction safety limit.".into());
        }
        let relative = entry_name.strip_prefix(prefix).unwrap_or_default();
        if relative.is_empty() { continue; }
        let clean = safe_relative_path(relative)?;
        let destination = minecraft_dir.join(clean);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Could not create CurseForge override folder: {e}"))?;
        }
        let mut output = fs::File::create(&destination).map_err(|e| format!("Could not create CurseForge override: {e}"))?;
        std::io::copy(&mut entry, &mut output).map_err(|e| format!("Could not extract CurseForge override: {e}"))?;
    }
    Ok(())
}

fn install_curseforge_modpack(
    project_id: u32,
    selected_file: &Value,
    fallback_name: &str,
) -> Result<String, String> {
    let (archive_name, archive_url, archive_size, archive_sha1) = curseforge_file_download_info(project_id, selected_file)?;
    if !archive_name.to_ascii_lowercase().ends_with(".zip") {
        return Err("CurseForge modpack download is not a ZIP archive.".into());
    }
    let cache_dir = home_dir()?.join(".cache/nova/curseforge-modpacks");
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Could not create CurseForge modpack cache: {e}"))?;
    let file_id = selected_file["id"].as_u64().unwrap_or(0);
    let archive_path = cache_dir.join(format!("curseforge-{project_id}-{file_id}.zip"));
    download_curseforge_file(&archive_url, &archive_path, archive_size, archive_sha1.as_deref())?;

    let manifest_bytes = (|| -> Result<Vec<u8>, String> {
        let file = fs::File::open(&archive_path).map_err(|e| format!("Could not open CurseForge modpack: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("CurseForge modpack is not a valid ZIP archive: {e}"))?;
        let mut manifest = archive.by_name("manifest.json").map_err(|e| format!("CurseForge modpack has no manifest.json: {e}"))?;
        if manifest.size() > 8 * 1024 * 1024 { return Err("CurseForge modpack manifest is unexpectedly large.".into()); }
        let mut bytes = Vec::new();
        manifest.read_to_end(&mut bytes).map_err(|e| format!("Could not read CurseForge modpack manifest: {e}"))?;
        Ok(bytes)
    })();
    let manifest_bytes = match manifest_bytes {
        Ok(bytes) => bytes,
        Err(error) => { let _ = fs::remove_file(&archive_path); return Err(error); }
    };
    let manifest: Value = match serde_json::from_slice(&manifest_bytes) {
        Ok(value) => value,
        Err(error) => { let _ = fs::remove_file(&archive_path); return Err(format!("Could not parse CurseForge manifest: {error}")); }
    };
    let minecraft_version = manifest["minecraft"]["version"].as_str().unwrap_or_default().to_string();
    if !valid_version(&minecraft_version) {
        let _ = fs::remove_file(&archive_path);
        return Err("CurseForge modpack manifest has an invalid Minecraft version.".into());
    }
    let loader_entry = manifest["minecraft"]["modLoaders"].as_array()
        .and_then(|items| items.iter().find(|item| item["primary"].as_bool() == Some(true)).or_else(|| items.first()));
    let (loader, loader_version) = if let Some(item) = loader_entry {
        let id = item["id"].as_str().unwrap_or_default();
        if let Some(version) = id.strip_prefix("fabric-") { ("fabric", version.to_string()) }
        else if let Some(version) = id.strip_prefix("forge-") { ("forge", version.to_string()) }
        else if let Some(version) = id.strip_prefix("neoforge-") { ("neoforge", version.to_string()) }
        else if let Some(version) = id.strip_prefix("quilt-") { ("quilt", version.to_string()) }
        else {
            let _ = fs::remove_file(&archive_path);
            return Err(format!("Unsupported CurseForge mod loader in modpack: {id}"));
        }
    } else { ("vanilla", String::new()) };
    if loader != "vanilla" && !valid_version(&loader_version) {
        let _ = fs::remove_file(&archive_path);
        return Err("CurseForge modpack declares an invalid loader version.".into());
    }
    let project_meta = match curseforge_request(&format!("/mods/{project_id}"), &[]) {
        Ok(value) => value,
        Err(error) => { let _ = fs::remove_file(&archive_path); return Err(error); }
    };
    let display_name = project_meta["data"]["name"].as_str()
        .or_else(|| manifest["name"].as_str())
        .unwrap_or(fallback_name).trim();
    let profile_name = if display_name.is_empty() { fallback_name.trim() } else { display_name };
    let profile_name = if profile_name.is_empty() { "CurseForge Modpack" } else { profile_name };
    let profile_id = next_profile_id(profile_name)?;
    if let Err(error) = create_prism_profile(profile_name.to_string(), minecraft_version.clone(), loader.to_string(), loader_version.clone()) {
        let _ = fs::remove_file(&archive_path);
        return Err(error);
    }
    let instance = match safe_instance_dir(&profile_id) {
        Ok(path) => path,
        Err(error) => { let _ = fs::remove_file(&archive_path); return Err(error); }
    };
    let minecraft_dir = content_game_dir(&instance);
    let mods_dir = mods_dir_for(&instance);
    let result = (|| -> Result<usize, String> {
        let files = manifest["files"].as_array().ok_or_else(|| "CurseForge manifest has no files list.".to_string())?;
        if files.len() > 2000 { return Err("CurseForge modpack lists more than 2,000 files; installation was stopped for safety.".into()); }
        let mut installed = 0usize;
        let mut downloaded_bytes = 0u64;
        for entry in files {
            if entry["required"].as_bool() == Some(false) { continue; }
            let dependency_project = entry["projectID"].as_u64().and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| "CurseForge manifest contains an invalid project ID.".to_string())?;
            let dependency_file = entry["fileID"].as_u64().ok_or_else(|| "CurseForge manifest contains an invalid file ID.".to_string())?;
            let response = curseforge_request(&format!("/mods/{dependency_project}/files/{dependency_file}"), &[])?;
            let file = &response["data"];
            let (filename, url, size, sha1) = curseforge_file_download_info(dependency_project, file)?;
            if !filename.to_ascii_lowercase().ends_with(".jar") {
                return Err(format!("Required modpack item '{filename}' is not a JAR; NOVA left the profile unmodified."));
            }
            download_curseforge_file(&url, &mods_dir.join(&filename), size, sha1.as_deref())?;
            let actual_size = fs::metadata(mods_dir.join(&filename)).map(|metadata| metadata.len()).unwrap_or(0);
            downloaded_bytes = downloaded_bytes.saturating_add(actual_size);
            if downloaded_bytes > 3 * 1024 * 1024 * 1024 {
                return Err("CurseForge modpack downloads exceed the 3 GiB safety limit.".into());
            }
            installed += 1;
        }
        let file = fs::File::open(&archive_path).map_err(|e| format!("Could not reopen CurseForge modpack: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("Could not reopen CurseForge modpack ZIP: {e}"))?;
        let override_dir = manifest["overrides"].as_str().filter(|v| !v.trim().is_empty()).unwrap_or("overrides");
        let safe_prefix = safe_relative_path(override_dir)?;
        let prefix = format!("{}/", safe_prefix.to_string_lossy().trim_end_matches('/'));
        let mut extracted = downloaded_bytes;
        copy_curseforge_overrides(&mut archive, &prefix, &minecraft_dir, &mut extracted)?;
        Ok(installed)
    })();
    let _ = fs::remove_file(&archive_path);
    match result {
        Ok(count) => {
            append_log("INFO", &format!("Installed CurseForge modpack {project_id} as profile {profile_id}"));
            Ok(format!("Installed CurseForge modpack '{profile_name}' as a new profile with {count} required files. Refresh the Library to see it."))
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&instance);
            append_log("ERROR", &format!("CurseForge modpack {project_id} install rolled back: {error}"));
            Err(format!("CurseForge modpack installation was rolled back: {error}"))
        }
    }
}

#[tauri::command]
fn install_curseforge_catalog_item(instance_id: String, project_id: String, content_type: String, world_name: Option<String>) -> Result<String, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported CurseForge category.".into()); }
    let mod_id: u32 = project_id.parse().map_err(|_| "Invalid CurseForge project ID.".to_string())?;
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" { return Err("Mods require a modded profile (Fabric, Forge, NeoForge or Quilt).".into()); }
    let mut params = vec![("pageSize", "50".to_string()), ("index", "0".to_string())];
    if content_type != "modpack" { params.push(("gameVersion", game_version.clone())); }
    if content_type == "mod" { params.push(("modLoaderType", curseforge_loader_type(&loader).to_string())); }
    let path = format!("/mods/{mod_id}/files");
    let response = curseforge_request(&path, &params)?;
    let files = response["data"].as_array().ok_or_else(|| "CurseForge returned no downloadable files.".to_string())?;
    let expected_ext = if content_type == "mod" { ".jar" } else { ".zip" };
    let selected = files.iter().find(|file| {
        file["isAvailable"].as_bool().unwrap_or(true)
            && file["fileName"].as_str().map(|n| n.to_ascii_lowercase().ends_with(expected_ext)).unwrap_or(false)
            && (content_type == "modpack" || file["gameVersions"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(game_version.as_str()))).unwrap_or(false))
    }).ok_or_else(|| format!("No available {expected_ext} file was found for Minecraft {game_version} and this profile."))?;
    let file_name = selected["fileName"].as_str().ok_or_else(|| "CurseForge file has no filename.".to_string())?;
    if file_name.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || file_name == "." || file_name == ".." { return Err("CurseForge returned an unsafe filename; the download was blocked.".into()); }
    let mut download_url = selected["downloadUrl"].as_str().unwrap_or_default().to_string();
    if download_url.is_empty() {
        let file_id = selected["id"].as_i64().ok_or_else(|| "CurseForge file has no numeric file ID.".to_string())?;
        let response = curseforge_request(&format!("/mods/{mod_id}/files/{file_id}/download-url"), &[])?;
        download_url = response["data"].as_str().unwrap_or_default().to_string();
    }
    if !valid_curseforge_download_url(&download_url) { return Err("CurseForge did not return an allowed HTTPS file URL.".into()); }
    let expected_size = selected["fileLength"].as_u64();
    let expected_sha1 = selected["hashes"].as_array().and_then(|a| a.iter().find(|h| h["algo"].as_i64() == Some(1))).and_then(|h| h["value"].as_str());
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    if content_type == "world" {
        let cache_dir = home_dir()?.join(".cache/nova/curseforge-worlds");
        fs::create_dir_all(&cache_dir).map_err(|e| format!("Could not create temporary world folder: {e}"))?;
        let archive = cache_dir.join(format!("curseforge-{mod_id}-{}", selected["id"].as_i64().unwrap_or(0).to_string() + ".zip"));
        download_curseforge_file(&download_url, &archive, expected_size, expected_sha1)?;
        let base_name = selected["displayName"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(file_name).trim_end_matches(".zip");
        let clean_name: String = base_name.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\') { '-' } else { c }).collect();
        let result = import_world_archive(instance_id, archive.to_string_lossy().to_string(), clean_name);
        let _ = fs::remove_file(&archive);
        return result;
    }
    if content_type == "modpack" {
        let name = selected["displayName"].as_str().unwrap_or("CurseForge Modpack");
        return install_curseforge_modpack(mod_id, selected, name);
    }
    if content_type == "mod" {
        let target_dir = mods_dir_for(&instance);
        fs::create_dir_all(&target_dir).map_err(|e| format!("Could not create mods folder: {e}"))?;
        let mut visited = HashSet::new();
        visited.insert(mod_id);
        let mut required_installed = 0usize;
        if let Some(dependencies) = selected["dependencies"].as_array() {
            for dependency in dependencies.iter().filter(|d| d["relationType"].as_i64() == Some(3)) {
                let required_id = dependency["modId"].as_u64().and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| "CurseForge returned an invalid required dependency ID.".to_string())?;
                required_installed += install_curseforge_required_dependencies(required_id, &game_version, &loader, &target_dir, &mut visited, 1)?;
            }
        }
        let destination = target_dir.join(file_name);
        download_curseforge_file(&download_url, &destination, expected_size, expected_sha1)?;
        append_log("INFO", &format!("Installed CurseForge mod {mod_id} and {required_installed} required dependencies into profile {instance_id}"));
        return Ok(format!("Installed {file_name} and resolved {required_installed} required dependencies."));
    }

    let target_dir = match content_type.as_str() {
        "mod" => { if !mods_dir_for(&instance).is_dir() { fs::create_dir_all(mods_dir_for(&instance)).map_err(|e| format!("Could not create mods folder: {e}"))?; } mods_dir_for(&instance) },
        "shader" => minecraft.join("shaderpacks"),
        "resourcepack" => minecraft.join("resourcepacks"),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose a world before installing a datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) || world == "." || world == ".." { return Err("Invalid world name.".into()); }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("Selected world was not found or has no level.dat file.".into()); }
            world_dir.join("datapacks")
        },
        _ => return Err("Unsupported CurseForge install target.".into()),
    };
    fs::create_dir_all(&target_dir).map_err(|e| format!("Could not create install folder: {e}"))?;
    let destination = target_dir.join(file_name);
    download_curseforge_file(&download_url, &destination, expected_size, expected_sha1)?;
    append_log("INFO", &format!("Installed CurseForge {content_type} {mod_id} into profile {instance_id}"));
    Ok(format!("Installed {file_name} from CurseForge into the selected profile."))
}

fn safe_relative_path(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.contains('\\') || value.starts_with('/') || value.contains('\0') {
        return Err("Archive contains an unsafe path; the operation was stopped.".into());
    }
    let path = Path::new(value);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            _ => return Err("Archive contains a path outside the target folder; the operation was stopped.".into()),
        }
    }
    if clean.as_os_str().is_empty() { return Err("Archive contains an empty path.".into()); }
    Ok(clean)
}

fn allowed_modrinth_download(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false; };
    if !scheme.eq_ignore_ascii_case("https") { return false; }
    let authority = rest.split('/').next().unwrap_or_default().to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') || authority.contains(':') { return false; }
    matches!(authority.as_str(),
        "cdn.modrinth.com" | "cdn-raw.modrinth.com" | "github.com" |
        "raw.githubusercontent.com" | "gitlab.com" | "release-assets.githubusercontent.com" |
        "objects.githubusercontent.com" | "github-releases.githubusercontent.com")
        || authority.ends_with(".githubusercontent.com")
        || authority.ends_with(".gitlabusercontent.com")
        || authority == "edge.forgecdn.net"
        || authority.ends_with(".forgecdn.net")
        || authority.ends_with(".curseforge.com")
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 0x0f) as usize] as char);
    }
    result
}

fn file_hashes(path: &Path) -> Result<(u64, String, String), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("Could not open downloaded file for verification: {e}"))?;
    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| format!("Could not read downloaded file for verification: {e}"))?;
        if read == 0 { break; }
        total = total.saturating_add(read as u64);
        sha1.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
    }
    let sha1_digest = sha1.finalize();
    let sha512_digest = sha512.finalize();
    Ok((total, bytes_to_hex(&sha1_digest), bytes_to_hex(&sha512_digest)))
}

fn verify_file(path: &Path, expected_size: Option<u64>, expected_sha1: Option<&str>, expected_sha512: Option<&str>) -> Result<(), String> {
    let (size, sha1, sha512) = file_hashes(path)?;
    if size == 0 || size > 2 * 1024 * 1024 * 1024 {
        return Err("Downloaded file is empty or larger than the 2 GiB safety limit.".into());
    }
    if let Some(expected) = expected_size {
        if size != expected { return Err(format!("Download size mismatch: expected {expected} bytes, received {size}.")); }
    }
    if let Some(expected) = expected_sha1 {
        if !sha1.eq_ignore_ascii_case(expected) { return Err("Downloaded file failed its SHA-1 integrity check.".into()); }
    }
    if let Some(expected) = expected_sha512 {
        if !sha512.eq_ignore_ascii_case(expected) { return Err("Downloaded file failed its SHA-512 integrity check.".into()); }
    }
    Ok(())
}

fn download_to_destination(
    url: &str,
    destination: &Path,
    expected_size: Option<u64>,
    expected_sha1: Option<&str>,
    expected_sha512: Option<&str>,
) -> Result<(), String> {
    if !allowed_modrinth_download(url) {
        return Err("Download blocked: the source URL is not an allowed HTTPS Modrinth/modpack host.".into());
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not create download folder: {e}"))?;
    }
    if destination.exists() {
        if verify_file(destination, expected_size, expected_sha1, expected_sha512).is_ok() { return Ok(()); }
        return Err(format!("A different file named '{}' already exists. It was left untouched; remove or rename it before retrying.", destination.file_name().and_then(|n| n.to_str()).unwrap_or("download")));
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let file_name = destination.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let temporary = destination.with_file_name(format!(".{file_name}.{}.{}.part", std::process::id(), nonce));
    let max_bytes = expected_size.filter(|size| *size > 0).unwrap_or(2 * 1024 * 1024 * 1024).min(2 * 1024 * 1024 * 1024);
    let output = Command::new("curl").args([
        "--fail", "--silent", "--show-error", "--location", "--retry", "2",
        "--connect-timeout", "12", "--max-time", "300", "--max-filesize",
    ]).arg(max_bytes.to_string()).args([
        "--proto", "=https", "--proto-redir", "=https",
        "--user-agent", "NOVA/0.9.0 (desktop Minecraft content manager)", "--output",
    ]).arg(&temporary).args(["--write-out", "\nNOVA_EFFECTIVE_URL:%{url_effective}"]).arg(url)
        .output().map_err(|e| format!("Could not start download: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Download failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let final_url = String::from_utf8_lossy(&output.stdout);
    let final_url = final_url.rsplit("NOVA_EFFECTIVE_URL:").next().unwrap_or_default().trim();
    if !allowed_modrinth_download(final_url) {
        let _ = fs::remove_file(&temporary);
        return Err("Download blocked: the final HTTPS redirect target is not an approved content host.".into());
    }
    if let Err(error) = verify_file(&temporary, expected_size, expected_sha1, expected_sha512) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, destination).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("Could not finalize downloaded file: {e}")
    })?;
    Ok(())
}

fn latest_compatible_catalog_version(project_id: &str, game_version: &str, loader: Option<&str>) -> Result<Value, String> {
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let mut params = vec![("game_versions", json!([game_version]).to_string()), ("include_changelog", "false".to_string())];
    if let Some(loader) = loader { params.push(("loaders", json!([loader]).to_string())); }
    let text = modrinth_get(&format!("/project/{project_id}/version"), &params)?;
    let versions: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse compatible project versions: {e}"))?;
    let list = versions.as_array().ok_or_else(|| "Modrinth returned an invalid version list.".to_string())?;
    list.iter().find(|v| v["version_type"].as_str() == Some("release"))
        .or_else(|| list.first()).cloned()
        .ok_or_else(|| format!("No compatible version was found for Minecraft {game_version}."))
}

fn download_project_archive(version: &Value, destination_dir: &Path, extensions: &[&str]) -> Result<PathBuf, String> {
    let files = version["files"].as_array().ok_or_else(|| "This project version has no downloadable files.".to_string())?;
    let chosen = files.iter().find(|f| f["primary"].as_bool() == Some(true) && extensions.iter().any(|ext| f["filename"].as_str().unwrap_or_default().to_lowercase().ends_with(ext)))
        .or_else(|| files.iter().find(|f| extensions.iter().any(|ext| f["filename"].as_str().unwrap_or_default().to_lowercase().ends_with(ext))))
        .ok_or_else(|| format!("No supported file ({}) was provided for this project.", extensions.join(", ")))?;
    let filename = chosen["filename"].as_str().ok_or_else(|| "Modrinth file has no filename.".to_string())?;
    let basename = Path::new(filename).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if basename != filename || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) { return Err("Modrinth returned an unsafe file name.".into()); }
    let url = chosen["url"].as_str().ok_or_else(|| "Modrinth file has no download URL.".to_string())?;
    let destination = destination_dir.join(filename);
    let hashes = &chosen["hashes"];
    download_to_destination(
        url,
        &destination,
        chosen["size"].as_u64(),
        hashes["sha1"].as_str(),
        hashes["sha512"].as_str(),
    )?;
    let mut magic = [0u8; 2];
    let mut file = fs::File::open(&destination).map_err(|e| format!("Could not verify archive: {e}"))?;
    file.read_exact(&mut magic).map_err(|e| format!("Downloaded file is incomplete: {e}"))?;
    if magic != *b"PK" { let _ = fs::remove_file(&destination); return Err("Downloaded file is not a valid ZIP/JAR archive.".into()); }
    Ok(destination)
}

fn next_profile_id(name: &str) -> Result<String, String> {
    let clean = name.trim();
    let mut base: String = clean.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else if c.is_whitespace() || c == '-' || c == '_' { '-' } else { '-' }).collect();
    while base.contains("--") { base = base.replace("--", "-"); }
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() { "nova-profile".to_string() } else { base };
    let dir = prism_data_dir()?.join("instances");
    let mut id = base.clone();
    let mut suffix = 2;
    while dir.join(&id).exists() { id = format!("{base}-{suffix}"); suffix += 1; }
    Ok(id)
}

fn copy_mrpack_overrides(archive: &mut ZipArchive<fs::File>, prefix: &str, minecraft_dir: &Path, total_bytes: &mut u64) -> Result<(), String> {
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| format!("Could not read modpack archive entry: {e}"))?;
        let raw_name = entry.name().to_string();
        if !raw_name.starts_with(prefix) || entry.is_dir() { continue; }
        if entry.size() > 1024 * 1024 * 1024 { return Err("A modpack override file exceeds the 1 GiB safety limit.".into()); }
        *total_bytes = total_bytes.saturating_add(entry.size());
        if *total_bytes > 3 * 1024 * 1024 * 1024 { return Err("Modpack contents exceed the 3 GiB extraction safety limit.".into()); }
        let relative = raw_name.strip_prefix(prefix).unwrap_or_default();
        if relative.is_empty() { continue; }
        let clean = safe_relative_path(relative)?;
        let target = minecraft_dir.join(clean);
        if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|e| format!("Could not create modpack override folder: {e}"))?; }
        let mut output = fs::File::create(&target).map_err(|e| format!("Could not create modpack override: {e}"))?;
        std::io::copy(&mut entry, &mut output).map_err(|e| format!("Could not extract modpack override: {e}"))?;
    }
    Ok(())
}

fn install_modrinth_modpack(instance_id: &str, project_id: &str, pack_name: &str, game_version: &str) -> Result<String, String> {
    let version = latest_compatible_catalog_version(project_id, game_version, None)?;
    let cache_dir = home_dir()?.join(".cache/nova/modpacks");
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Could not create modpack cache: {e}"))?;
    let archive_path = download_project_archive(&version, &cache_dir, &[".mrpack"])?;
    let index_bytes = {
        let file = fs::File::open(&archive_path).map_err(|e| format!("Could not open downloaded modpack: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("Downloaded modpack is not a valid ZIP archive: {e}"))?;
        let mut index = archive.by_name("modrinth.index.json").map_err(|e| format!("This .mrpack has no modrinth.index.json: {e}"))?;
        if index.size() > 8 * 1024 * 1024 { return Err("Modpack index is unexpectedly large.".into()); }
        let mut bytes = Vec::new();
        index.read_to_end(&mut bytes).map_err(|e| format!("Could not read modpack index: {e}"))?;
        bytes
    };
    let manifest: Value = serde_json::from_slice(&index_bytes).map_err(|e| format!("Could not parse modpack index: {e}"))?;
    if manifest["formatVersion"].as_u64() != Some(1) { return Err("Unsupported Modrinth modpack format. Only format version 1 is supported.".into()); }
    let deps = &manifest["dependencies"];
    let mc = deps["minecraft"].as_str().ok_or_else(|| "Modpack does not declare its Minecraft version.".to_string())?.to_string();
    let (loader, loader_version) = if let Some(v) = deps["fabric-loader"].as_str() { ("fabric", v.to_string()) }
        else if let Some(v) = deps["forge"].as_str() { ("forge", v.to_string()) }
        else if let Some(v) = deps["neoforge"].as_str() { ("neoforge", v.to_string()) }
        else if let Some(v) = deps["quilt-loader"].as_str() { ("quilt", v.to_string()) }
        else { ("vanilla", String::new()) };
    if !valid_version(&mc) || (!loader_version.is_empty() && !valid_version(&loader_version)) { return Err("Modpack contains an invalid game or loader version.".into()); }
    let safe_name = if pack_name.trim().is_empty() { manifest["name"].as_str().unwrap_or("Modrinth Modpack") } else { pack_name };
    let new_id = next_profile_id(safe_name)?;
    create_prism_profile(safe_name.to_string(), mc.clone(), loader.to_string(), loader_version.clone())?;
    let instance_dir = safe_instance_dir(&new_id)?;
    let minecraft_dir = instance_dir.join("minecraft");
    let install_result = (|| -> Result<usize, String> {
        let files = manifest["files"].as_array().ok_or_else(|| "Modpack index has no files list.".to_string())?;
        if files.len() > 20000 { return Err("Modpack lists too many files; installation was stopped.".into()); }
        let mut installed = 0usize;
        let mut downloaded_bytes = 0u64;
        for entry in files {
            if entry["env"]["client"].as_str() == Some("unsupported") { continue; }
            let rel = entry["path"].as_str().ok_or_else(|| "A modpack file entry has no path.".to_string())?;
            let clean = safe_relative_path(rel)?;
            let urls = entry["downloads"].as_array().ok_or_else(|| format!("Modpack entry {rel} has no download URLs."))?;
            let target = minecraft_dir.join(clean);
            let mut last_error = None;
            let mut success = false;
            for url in urls.iter().filter_map(Value::as_str) {
                let hashes = &entry["hashes"];
                match download_to_destination(url, &target, entry["fileSize"].as_u64(), hashes["sha1"].as_str(), hashes["sha512"].as_str()) {
                    Ok(()) => { success = true; break; },
                    Err(e) => last_error = Some(e),
                }
            }
            if !success { return Err(last_error.unwrap_or_else(|| format!("No usable download URL for {rel}."))); }
            downloaded_bytes = downloaded_bytes.saturating_add(fs::metadata(&target).map(|m| m.len()).unwrap_or(0));
            if downloaded_bytes > 3 * 1024 * 1024 * 1024 { return Err("Modpack downloads exceed the 3 GiB safety limit.".into()); }
            installed += 1;
        }
        let mut archive = ZipArchive::new(fs::File::open(&archive_path).map_err(|e| format!("Could not reopen modpack: {e}"))?)
            .map_err(|e| format!("Could not reopen modpack archive: {e}"))?;
        let mut extracted = downloaded_bytes;
        copy_mrpack_overrides(&mut archive, "overrides/", &minecraft_dir, &mut extracted)?;
        copy_mrpack_overrides(&mut archive, "client-overrides/", &minecraft_dir, &mut extracted)?;
        Ok(installed)
    })();
    let _ = fs::remove_file(&archive_path);
    match install_result {
        Ok(count) => {
            append_log("INFO", &format!("Installed Modrinth modpack {project_id} as profile {new_id}"));
            Ok(format!("Installed modpack '{safe_name}' as a new Prism profile with {count} downloaded files. Refresh the Library to see it."))
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&instance_dir);
            append_log("ERROR", &format!("Modpack install failed for {project_id}: {error}"));
            Err(format!("Modpack installation was rolled back: {error}"))
        }
    }
}

#[tauri::command]
fn install_modrinth_catalog_item(instance_id: String, project_id: String, content_type: String, world_name: Option<String>) -> Result<String, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported content type.".into()); }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" { return install_modrinth_mod(instance_id, project_id); }
    if content_type == "modpack" {
        let project_text = modrinth_get(&format!("/project/{project_id}"), &[])?;
        let project: Value = serde_json::from_str(&project_text).map_err(|e| format!("Could not read modpack details: {e}"))?;
        let name = project["title"].as_str().unwrap_or("Modrinth Modpack");
        return install_modrinth_modpack(&instance_id, &project_id, name, &game_version);
    }
    if content_type == "mod" && loader == "vanilla" { return Err("Mods need a mod loader.".into()); }
    let version = latest_compatible_catalog_version(&project_id, &game_version, None)?;
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (target_dir, extensions) = match content_type.as_str() {
        "shader" => (minecraft.join("shaderpacks"), vec![".zip"]),
        "resourcepack" => (minecraft.join("resourcepacks"), vec![".zip"]),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose a world before installing a datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) || world == "." || world == ".." { return Err("Invalid world name.".into()); }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("The selected world was not found or has no level.dat file.".into()); }
            (world_dir.join("datapacks"), vec![".zip"])
        }
        _ => return Err("This package type cannot be installed into the selected profile.".into()),
    };
    fs::create_dir_all(&target_dir).map_err(|e| format!("Could not create target folder: {e}"))?;
    let downloaded = download_project_archive(&version, &target_dir, &extensions)?;
    let filename = downloaded.file_name().and_then(|n| n.to_str()).unwrap_or("package.zip").to_string();
    append_log("INFO", &format!("Installed Modrinth {content_type} {project_id} to profile {instance_id}"));
    Ok(format!("Installed {filename} into {content_type} folder."))
}

#[tauri::command]
fn get_instance_worlds(instance_id: String) -> Result<Vec<String>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let saves = content_game_dir(&instance).join("saves");
    if !saves.is_dir() { return Ok(Vec::new()); }
    let mut result = Vec::new();
    for entry in fs::read_dir(saves).map_err(|e| format!("Could not read worlds folder: {e}"))? {
        let entry = entry.map_err(|e| format!("Could not read world entry: {e}"))?;
        let path = entry.path();
        if path.is_dir() && path.join("level.dat").is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) { result.push(name.to_string()); }
        }
    }
    result.sort_by_key(|s| s.to_lowercase());
    Ok(result)
}

#[tauri::command]
fn open_worlds_folder(instance_id: String) -> Result<(), String> {
    let instance = safe_instance_dir(&instance_id)?;
    let worlds = content_game_dir(&instance).join("saves");
    fs::create_dir_all(&worlds).map_err(|e| format!("Could not create worlds folder: {e}"))?;
    Command::new("xdg-open").arg(&worlds).spawn().map(|_| ()).map_err(|e| format!("Could not open worlds folder: {e}"))
}

#[tauri::command]
fn import_world_archive(instance_id: String, archive_path: String, world_name: String) -> Result<String, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let name = world_name.trim();
    if name.is_empty() || name.len() > 100 || name.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || name == "." || name == ".." {
        return Err("World name must be 1–100 characters and cannot contain path separators.".into());
    }
    let source = PathBuf::from(&archive_path);
    if !source.is_file() || source.extension().and_then(|e| e.to_str()).map(|e| !e.eq_ignore_ascii_case("zip")).unwrap_or(true) {
        return Err("Choose a valid .zip world archive.".into());
    }
    let save_dir = content_game_dir(&instance).join("saves");
    fs::create_dir_all(&save_dir).map_err(|e| format!("Could not create saves folder: {e}"))?;
    let destination = save_dir.join(name);
    if destination.exists() { return Err(format!("A world named '{name}' already exists in this profile.")); }
    let result = (|| -> Result<(), String> {
        let file = fs::File::open(&source).map_err(|e| format!("Could not open world ZIP: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("This file is not a valid ZIP archive: {e}"))?;
        if archive.len() > 50000 { return Err("World archive contains too many entries.".into()); }
        let mut world_roots: Vec<PathBuf> = Vec::new();
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| format!("Could not inspect world ZIP: {e}"))?;
            if entry.is_dir() { continue; }
            let rel = safe_relative_path(entry.name())?;
            if rel.file_name().and_then(|n| n.to_str()) == Some("level.dat") {
                let root = rel.parent().map(Path::to_path_buf).unwrap_or_default();
                if !world_roots.contains(&root) { world_roots.push(root); }
            }
        }
        if world_roots.len() != 1 { return Err("ZIP must contain exactly one Java world with a level.dat file. Bedrock worlds are not supported by this importer.".into()); }
        let root = world_roots.remove(0);
        let mut total = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| format!("Could not read world file: {e}"))?;
            if entry.is_dir() { continue; }
            let rel = safe_relative_path(entry.name())?;
            let stripped = if root.as_os_str().is_empty() { Some(rel.as_path()) } else { rel.strip_prefix(&root).ok() };
            let Some(relative) = stripped else { continue; };
            if relative.as_os_str().is_empty() { continue; }
            total = total.saturating_add(entry.size());
            if total > 4 * 1024 * 1024 * 1024 { return Err("World archive expands beyond the 4 GiB safety limit.".into()); }
            let target = destination.join(relative);
            if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|e| format!("Could not create world folder: {e}"))?; }
            let mut output = fs::File::create(&target).map_err(|e| format!("Could not write world file: {e}"))?;
            std::io::copy(&mut entry, &mut output).map_err(|e| format!("Could not extract world file: {e}"))?;
        }
        if !destination.join("level.dat").is_file() { return Err("The archive did not produce a valid world folder.".into()); }
        Ok(())
    })();
    if let Err(error) = result { let _ = fs::remove_dir_all(&destination); return Err(error); }
    append_log("INFO", &format!("Imported world '{name}' into profile {instance_id}"));
    Ok(format!("Imported world '{name}' into this profile."))
}


#[derive(Debug, Clone, Serialize)]
struct InstalledContent {
    category: String,
    filename: String,
    display_name: String,
    enabled: bool,
    size_bytes: u64,
    world_name: Option<String>,
}

fn append_installed_files(
    result: &mut Vec<InstalledContent>,
    dir: &Path,
    category: &str,
    extension: &str,
    world_name: Option<String>,
) -> Result<(), String> {
    if !dir.is_dir() { return Ok(()); }
    for entry in fs::read_dir(dir).map_err(|e| format!("Could not read {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("Could not read content entry: {e}"))?;
        let path = entry.path();
        if !path.is_file() { continue; }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue; };
        let disabled_suffix = format!("{extension}.disabled");
        let enabled = if filename.to_ascii_lowercase().ends_with(&disabled_suffix) { false }
            else if filename.to_ascii_lowercase().ends_with(extension) { true }
            else { continue; };
        let without_disabled = filename.strip_suffix(".disabled").unwrap_or(&filename);
        let display_name = without_disabled.strip_suffix(extension).unwrap_or(without_disabled)
            .replace('_', " ").replace('-', " ");
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        result.push(InstalledContent { category: category.to_string(), filename, display_name, enabled, size_bytes, world_name: world_name.clone() });
    }
    Ok(())
}

#[tauri::command]
fn get_installed_content(instance_id: String) -> Result<Vec<InstalledContent>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let mut result = Vec::new();
    append_installed_files(&mut result, &mods_dir_for(&instance), "mod", ".jar", None)?;
    append_installed_files(&mut result, &minecraft.join("shaderpacks"), "shader", ".zip", None)?;
    append_installed_files(&mut result, &minecraft.join("resourcepacks"), "resourcepack", ".zip", None)?;
    let saves = minecraft.join("saves");
    if saves.is_dir() {
        for entry in fs::read_dir(&saves).map_err(|e| format!("Could not read saved worlds: {e}"))? {
            let entry = entry.map_err(|e| format!("Could not read saved world: {e}"))?;
            let world_dir = entry.path();
            if !world_dir.is_dir() || !world_dir.join("level.dat").is_file() { continue; }
            let Some(world_name) = world_dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue; };
            result.push(InstalledContent { category: "world".into(), filename: world_name.clone(), display_name: world_name.clone(), enabled: true, size_bytes: 0, world_name: None });
            append_installed_files(&mut result, &world_dir.join("datapacks"), "datapack", ".zip", Some(world_name))?;
        }
    }
    result.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())));
    Ok(result)
}

#[tauri::command]
fn toggle_installed_content(instance_id: String, category: String, filename: String, enabled: bool, world_name: Option<String>) -> Result<(), String> {
    if filename.is_empty() || filename.len() > 255 || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || filename == "." || filename == ".." {
        return Err("Invalid content filename.".into());
    }
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (directory, extension) = match category.as_str() {
        "mod" => (mods_dir_for(&instance), ".jar"),
        "shader" => (minecraft.join("shaderpacks"), ".zip"),
        "resourcepack" => (minecraft.join("resourcepacks"), ".zip"),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose the world that owns this datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || world == "." || world == ".." {
                return Err("Invalid world name.".into());
            }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("The selected world was not found.".into()); }
            (world_dir.join("datapacks"), ".zip")
        }
        _ => return Err("This content type cannot be toggled.".into()),
    };
    fs::create_dir_all(&directory).map_err(|e| format!("Could not access content folder: {e}"))?;
    let source = directory.join(&filename);
    let target = if enabled {
        if !filename.ends_with(&format!("{extension}.disabled")) { return Err("This item is not currently disabled.".into()); }
        directory.join(filename.trim_end_matches(".disabled"))
    } else {
        if !filename.ends_with(extension) { return Err("This item is not currently enabled.".into()); }
        directory.join(format!("{filename}.disabled"))
    };
    if target.exists() { return Err("A file with the target name already exists; no files were changed.".into()); }
    fs::rename(&source, &target).map_err(|e| format!("Could not change content state: {e}"))?;
    append_log("INFO", &format!("Set {category} {filename} in {instance_id} enabled={enabled}"));
    Ok(())
}

#[tauri::command]
fn get_installed_mods(instance_id: String) -> Result<Vec<ModFile>, String> {
    let instance_dir = safe_instance_dir(&instance_id)?;
    let mods_dir = mods_dir_for(&instance_dir);
    if !mods_dir.is_dir() { return Ok(Vec::new()); }
    let entries = fs::read_dir(&mods_dir).map_err(|e| format!("Cannot read mods folder: {e}"))?;
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read mod entry: {e}"))?;
        let path = entry.path(); if !path.is_file() { continue; }
        let Some(filename) = path.file_name().and_then(|v| v.to_str()).map(str::to_string) else { continue; };
        let enabled = filename.ends_with(".jar");
        if !enabled && !filename.ends_with(".jar.disabled") { continue; }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        result.push(ModFile { display_name: display_mod_name(&filename), filename, enabled, size_bytes });
    }
    result.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    Ok(result)
}
#[tauri::command]
fn toggle_mod(instance_id: String, filename: String, enabled: bool) -> Result<(), String> {
    if filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) || filename == "." || filename == ".." { return Err("Invalid mod filename.".into()); }
    let instance_dir = safe_instance_dir(&instance_id)?; let mods_dir = mods_dir_for(&instance_dir);
    fs::create_dir_all(&mods_dir).map_err(|e| format!("Cannot access mods folder: {e}"))?;
    let source = mods_dir.join(&filename);
    if enabled {
        if !filename.ends_with(".jar.disabled") { return Err("This mod is not a disabled .jar file.".into()); }
        let destination = mods_dir.join(filename.trim_end_matches(".disabled"));
        if destination.exists() { return Err("An enabled file with that name already exists.".into()); }
        fs::rename(source, destination).map_err(|e| format!("Could not enable mod: {e}"))?;
    } else {
        if !filename.ends_with(".jar") { return Err("Only .jar mods can be disabled.".into()); }
        let destination = mods_dir.join(format!("{filename}.disabled"));
        if destination.exists() { return Err("A disabled copy with that name already exists.".into()); }
        fs::rename(source, destination).map_err(|e| format!("Could not disable mod: {e}"))?;
    }
    append_log("INFO", &format!("Toggled mod {filename} in instance {instance_id}; enabled={enabled}"));
    Ok(())
}
#[tauri::command]
fn open_mods_folder(instance_id: String) -> Result<(), String> {
    let instance_dir = safe_instance_dir(&instance_id)?; let mods_dir = mods_dir_for(&instance_dir);
    fs::create_dir_all(&mods_dir).map_err(|e| format!("Could not create mods folder: {e}"))?;
    Command::new("xdg-open").arg(&mods_dir).spawn().map(|_| ()).map_err(|e| format!("Could not open mods folder: {e}"))
}
#[tauri::command]
fn get_nova_logs() -> Result<String, String> {
    let path = app_log_path()?;
    match fs::read_to_string(path) { Ok(text) => { let lines: Vec<&str> = text.lines().collect(); Ok(lines.iter().rev().take(800).rev().copied().collect::<Vec<_>>().join("\n")) }, Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("No NOVA log entries yet. Application actions will appear here.".into()), Err(e) => Err(format!("Could not read NOVA logs: {e}")) }
}
#[tauri::command]
fn get_instance_log(instance_id: String) -> Result<String, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let candidates = [instance.join("minecraft/logs/latest.log"), instance.join(".minecraft/logs/latest.log"), instance.join("logs/latest.log")];
    let Some(path) = candidates.iter().find(|p| p.is_file()) else { return Ok("No latest.log exists for this profile yet. Start Minecraft once and check again.".into()); };
    let text = fs::read_to_string(path).map_err(|e| format!("Could not read Minecraft log: {e}"))?;
    let lines: Vec<&str> = text.lines().collect();
    Ok(lines.iter().rev().take(2500).rev().copied().collect::<Vec<_>>().join("\n"))
}
#[tauri::command]
fn write_nova_log(level: String, message: String) -> Result<(), String> {
    let safe_level = match level.to_uppercase().as_str() { "ERROR"=>"ERROR", "WARN"=>"WARN", "DEBUG"=>"DEBUG", _=>"INFO" };
    if message.len() > 4000 { return Err("Log message is too long.".into()); }
    append_log(safe_level, &message); Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_prism_instances, launch_prism_instance, get_minecraft_versions, get_loader_versions,
            create_prism_profile, search_modrinth_mods, install_modrinth_mod, get_installed_mods, toggle_mod, open_mods_folder,
            get_nova_logs, get_instance_log, write_nova_log,
            search_modrinth_catalog, install_modrinth_catalog_item, get_instance_worlds, open_worlds_folder, import_world_archive,
            search_curseforge_catalog, install_curseforge_catalog_item, get_curseforge_api_key_status, save_curseforge_api_key,
            rename_prism_instance, open_prism_instance_folder, get_installed_content, toggle_installed_content, configure_prism_auto_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running NOVA");
}
