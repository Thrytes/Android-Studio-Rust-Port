//! AVD definitions, system images and hardware profiles for the Device Manager.
//!
//! An AVD is two INI files: `<name>.ini` records where the AVD lives and the
//! `config.ini` inside the AVD directory describes its image, hardware and
//! resources. The SDK side supplies system images as
//! `system-images/<api>/<variant>/<abi>` directories and hardware profiles as a
//! small XML document. This module turns all of that into plain Rust values and
//! generates a `config.ini` for a new AVD.
//!
//! Parsing is deliberately tolerant: AVD files are user-editable and SDK
//! directories may be missing, so malformed lines and absent paths are skipped
//! instead of failing the whole scan. Nothing in this module panics.
//!
//! The scanned images can be narrowed for the creation flow with
//! [`filter_images`]: API levels accept `34`, `android-34` or `API 34`, and the
//! ABI accepts an exact image ABI or `host` for the machine running the IDE.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// One AVD as described by its `config.ini`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvdInfo {
    pub name: String,
    pub path: PathBuf,
    pub target: String,
    pub abi: String,
    pub sysdir: String,
    pub device: String,
    pub ram_mb: Option<u32>,
}

/// Parse INI text into key/value pairs.
///
/// AVD files use the plain `key=value` subset of Java properties: `#` starts a
/// comment line and surrounding whitespace is insignificant. The value keeps
/// everything after the first `=`, so paths and command lines survive intact.
pub fn parse_ini(text: &str) -> HashMap<String, String> {
    // Windows tools sometimes write a UTF-8 BOM; it is not part of the first key.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut values = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            values.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    values
}

/// Build an [`AvdInfo`] from a parsed `config.ini`.
///
/// Unknown or missing keys become empty strings: an AVD can be incomplete while
/// it is being created, and the Device Manager still has to list it.
pub fn from_ini(name: &str, path: &Path, ini: &HashMap<String, String>) -> AvdInfo {
    let value = |key: &str| ini.get(key).cloned().unwrap_or_default();
    AvdInfo {
        name: name.to_string(),
        path: path.to_path_buf(),
        target: value("target"),
        abi: value("abi.type"),
        sysdir: value("image.sysdir.1"),
        device: value("hw.device.name"),
        ram_mb: ini.get("hw.ramSize").and_then(|value| parse_ram(value)),
    }
}

/// `hw.ramSize` is normally plain megabytes, but older AVDs wrote a `M` suffix.
fn parse_ram(value: &str) -> Option<u32> {
    let value = value.trim();
    let digits = if value.ends_with('M') || value.ends_with('m') {
        // The suffix is ASCII, so trimming one byte stays on a char boundary.
        &value[..value.len() - 1]
    } else {
        value
    };
    digits.trim().parse().ok()
}

/// One system image installed under `<sdk>/system-images`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemImage {
    pub api: String,
    pub variant: String,
    pub abi: String,
    pub path: PathBuf,
}

/// Scan `<sdk>/system-images/<api>/<variant>/<abi>` directories.
///
/// The triple is exactly how the SDK manager lays images out. A missing SDK or
/// `system-images` directory simply yields nothing, and the result is sorted so
/// the Device Manager lists images in a stable order.
pub fn system_images(sdk: &Path) -> Vec<SystemImage> {
    let root = sdk.join("system-images");
    let mut images = Vec::new();
    for api in subdirectories(&root) {
        for variant in subdirectories(&api) {
            for abi in subdirectories(&variant) {
                let abi_name = file_name(&abi);
                images.push(SystemImage {
                    api: file_name(&api),
                    variant: file_name(&variant),
                    abi: abi_name,
                    path: abi,
                });
            }
        }
    }
    // `read_dir` order is arbitrary; callers compare and display these lists.
    images.sort_by(|left, right| {
        (&left.api, &left.variant, &left.abi).cmp(&(&right.api, &right.variant, &right.abi))
    });
    images
}

/// ABI of the host in Android system-image spelling.
///
/// `host` in a filter resolves to this so the creation flow can preselect an
/// image that runs natively. Unknown architectures are returned unchanged.
pub fn host_abi_for(arch: &str) -> String {
    match arch {
        "x86_64" => "x86_64".to_string(),
        "x86" => "x86".to_string(),
        "aarch64" => "arm64-v8a".to_string(),
        "arm" => "armeabi-v7a".to_string(),
        other => other.to_string(),
    }
}

/// [`host_abi_for`] for the machine this process runs on.
pub fn host_abi() -> String {
    host_abi_for(std::env::consts::ARCH)
}

/// Distinct API levels in `images`, sorted.
pub fn api_levels(images: &[SystemImage]) -> Vec<String> {
    let mut levels: Vec<String> = images.iter().map(|image| image.api.clone()).collect();
    levels.sort();
    levels.dedup();
    levels
}

/// Distinct ABIs available for `api`, sorted.
///
/// An empty `api` lists every ABI; the API matching is the same as
/// [`filter_images`].
pub fn abis(images: &[SystemImage], api: &str) -> Vec<String> {
    let mut found: Vec<String> = images
        .iter()
        .filter(|image| api_matches(&image.api, api))
        .map(|image| image.abi.clone())
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Images matching an API level and ABI, in the input order.
///
/// Empty filters match everything. `api` accepts `34`, `android-34` or
/// `API 34`; `abi` is case-insensitive and `host` resolves to [`host_abi`].
pub fn filter_images<'a>(images: &'a [SystemImage], api: &str, abi: &str) -> Vec<&'a SystemImage> {
    let abi = if abi.trim().eq_ignore_ascii_case("host") {
        host_abi()
    } else {
        abi.trim().to_string()
    };
    images
        .iter()
        .filter(|image| api_matches(&image.api, api) && abi_matches(&image.abi, &abi))
        .collect()
}

/// First image matching the filters, or `None`.
pub fn select_image<'a>(
    images: &'a [SystemImage],
    api: &str,
    abi: &str,
) -> Option<&'a SystemImage> {
    filter_images(images, api, abi).into_iter().next()
}

/// Compare an image's API directory (`android-34`) with a user filter.
fn api_matches(image_api: &str, wanted: &str) -> bool {
    wanted.trim().is_empty() || api_level(image_api) == api_level(wanted)
}

/// Normalize `android-34`, `API 34` and `34` to the same token.
fn api_level(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    let value = value.strip_prefix("android-").unwrap_or(&value);
    value
        .strip_prefix("api")
        .unwrap_or(value)
        .trim()
        .to_string()
}

/// Case-insensitive ABI match; an empty filter matches every ABI.
fn abi_matches(image_abi: &str, wanted: &str) -> bool {
    wanted.is_empty() || image_abi.eq_ignore_ascii_case(wanted)
}

/// Sorted child directories; a missing or unreadable directory is empty.
fn subdirectories(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    paths.sort();
    paths
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A hardware profile from the emulator's devices XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareProfile {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub density: u32,
}

/// Read `<device id="..." name="...">` entries from the hardware profile XML.
///
/// Only the simple XML subset the SDK ships is understood: elements with
/// double- or single-quoted attributes. Screen geometry may sit on the device
/// itself or on a nested `<skin>` element; when both are absent the dimension
/// is `0` (unknown). Entries without an id and a name are not profiles.
pub fn parse_hardware_profiles(xml: &str) -> Vec<HardwareProfile> {
    let mut profiles = Vec::new();
    let mut current: Option<ProfileBuilder> = None;
    let mut depth = 0usize;
    let mut text = xml;

    while let Some((tag, after)) = next_tag(text) {
        text = after;
        match tag.name {
            "device" if !tag.closing => {
                if depth == 0 {
                    let builder = ProfileBuilder::new(tag.attributes);
                    if tag.self_closing {
                        if let Some(profile) = builder.finish() {
                            profiles.push(profile);
                        }
                    } else {
                        depth = 1;
                        current = Some(builder);
                    }
                } else if !tag.self_closing {
                    // Nested elements of a device are not profiles themselves,
                    // but they must not end the outer device early either.
                    depth += 1;
                }
            }
            "device" if tag.closing && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    if let Some(builder) = current.take() {
                        if let Some(profile) = builder.finish() {
                            profiles.push(profile);
                        }
                    }
                }
            }
            "skin" if !tag.closing && depth > 0 => {
                if let Some(builder) = current.as_mut() {
                    builder.fill_from_skin(tag.attributes);
                }
            }
            _ => {}
        }
    }

    // Tolerate a truncated document: the last open device is still usable data.
    if let Some(builder) = current.take() {
        if let Some(profile) = builder.finish() {
            profiles.push(profile);
        }
    }
    profiles
}

/// Accumulates one `<device>` element before it is known to be complete.
struct ProfileBuilder {
    id: Option<String>,
    name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    density: Option<u32>,
}

impl ProfileBuilder {
    fn new(attributes: &str) -> Self {
        Self {
            id: attribute(attributes, "id").map(|value| value.trim().to_string()),
            name: attribute(attributes, "name").map(|value| value.trim().to_string()),
            width: number(attributes, "width"),
            height: number(attributes, "height"),
            density: number(attributes, "density"),
        }
    }

    /// A nested `<skin>` carries the screen geometry when the device omits it.
    fn fill_from_skin(&mut self, attributes: &str) {
        self.width = self.width.or_else(|| number(attributes, "width"));
        self.height = self.height.or_else(|| number(attributes, "height"));
        self.density = self.density.or_else(|| number(attributes, "density"));
    }

    fn finish(self) -> Option<HardwareProfile> {
        // id and name identify the profile; geometry is optional metadata.
        let id = self.id.filter(|value| !value.is_empty())?;
        let name = self.name.filter(|value| !value.is_empty())?;
        Some(HardwareProfile {
            id,
            name,
            width: self.width.unwrap_or(0),
            height: self.height.unwrap_or(0),
            density: self.density.unwrap_or(0),
        })
    }
}

fn number(attributes: &str, name: &str) -> Option<u32> {
    attribute(attributes, name).and_then(|value| value.trim().parse().ok())
}

/// One element tag from the simple XML subset.
struct Tag<'a> {
    name: &'a str,
    /// Everything after the element name, including the leading whitespace.
    attributes: &'a str,
    closing: bool,
    self_closing: bool,
}

/// Next element tag, skipping comments, declarations and processing
/// instructions. Returns the tag and the text that follows it.
fn next_tag<'a>(mut text: &'a str) -> Option<(Tag<'a>, &'a str)> {
    loop {
        let open = text.find('<')?;
        let rest = &text[open + 1..];

        if let Some(comment) = rest.strip_prefix("!--") {
            // A comment may contain `>`; only `-->` ends it.
            let end = comment.find("-->")?;
            text = &comment[end + 3..];
            continue;
        }
        if rest.starts_with('!') || rest.starts_with('?') {
            let end = rest.find('>')?;
            text = &rest[end + 1..];
            continue;
        }

        let end = tag_end(rest)?;
        let inner = &rest[..end];
        let after = &rest[end + 1..];

        let closing = inner.starts_with('/');
        let inner = inner.trim_start_matches('/');
        let self_closing = inner.trim_end().ends_with('/');
        let inner = inner.trim_end_matches('/').trim_end();
        let name_end = inner
            .find(|character: char| character.is_whitespace())
            .unwrap_or(inner.len());

        return Some((
            Tag {
                name: &inner[..name_end],
                attributes: &inner[name_end..],
                closing,
                self_closing,
            },
            after,
        ));
    }
}

/// Index of the `>` ending a tag, ignoring `>` inside quoted values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in text.char_indices() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// First attribute called `name` in a tag's attribute text.
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let name_end = rest
            .find(|character: char| character.is_whitespace() || character == '=')
            .unwrap_or(rest.len());
        let attribute_name = &rest[..name_end];
        rest = rest[name_end..].trim_start();

        let Some(after_equals) = rest.strip_prefix('=') else {
            // A bare word carries no value; skip it and keep scanning.
            if name_end == 0 {
                return None;
            }
            continue;
        };
        rest = after_equals.trim_start();

        let value = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let start = quote.len_utf8();
                match rest[start..].find(quote) {
                    Some(end) => {
                        let value = &rest[start..start + end];
                        rest = &rest[start + end + quote.len_utf8()..];
                        value
                    }
                    // Unterminated quote: the rest of the text is the value.
                    None => {
                        let value = &rest[start..];
                        rest = "";
                        value
                    }
                }
            }
            _ => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let value = &rest[..end];
                rest = &rest[end..];
                value
            }
        };

        if attribute_name == name {
            return Some(value);
        }
    }
    None
}

/// Check that an AVD name is safe to use as a directory name.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("AVD name must not be empty".to_string());
    }
    if name.chars().count() > 64 {
        return Err("AVD name must be at most 64 characters".to_string());
    }
    // Separators are checked first so the message names the real problem.
    if name.contains('/') || name.contains('\\') {
        return Err("AVD name must not contain path separators".to_string());
    }
    if let Some(bad) = name
        .chars()
        .find(|character| !is_name_character(*character))
    {
        return Err(format!(
            "AVD name contains unsupported character {bad:?}; use letters, digits, space, '_', '-' or '.'"
        ));
    }
    Ok(())
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, ' ' | '_' | '-' | '.')
}

/// Check a RAM size the emulator can actually use.
pub fn validate_ram(ram_mb: u32) -> Result<(), String> {
    if (256..=8192).contains(&ram_mb) {
        Ok(())
    } else {
        Err(format!(
            "RAM must be between 256 and 8192 MB, got {ram_mb} MB"
        ))
    }
}

/// Render the `config.ini` for a new AVD.
///
/// Keys and values follow what the emulator reads from a real AVD (see the
/// `AvdId`, `avd.ini.*`, `hw.*` and `image.sysdir.1` entries), so the generated
/// file can be launched without further rewriting.
pub fn config_ini(
    name: &str,
    image: &SystemImage,
    ram_mb: u32,
    cores: u32,
    profile: &HardwareProfile,
) -> String {
    let mut text = String::new();
    push_entry(&mut text, "AvdId", name);
    push_entry(&mut text, "avd.ini.displayname", name);
    push_entry(&mut text, "avd.ini.encoding", "UTF-8");
    push_entry(&mut text, "abi.type", &image.abi);
    push_entry(&mut text, "hw.cpu.arch", cpu_arch(&image.abi));
    push_entry(&mut text, "hw.cpu.ncore", &cores.to_string());
    push_entry(&mut text, "hw.device.name", &profile.id);
    push_entry(&mut text, "hw.lcd.density", &profile.density.to_string());
    push_entry(&mut text, "hw.lcd.height", &profile.height.to_string());
    push_entry(&mut text, "hw.lcd.width", &profile.width.to_string());
    push_entry(&mut text, "hw.ramSize", &ram_mb.to_string());
    push_entry(&mut text, "image.sysdir.1", &image.path.to_string_lossy());
    text
}

/// A validated new AVD: the chosen system image and its generated config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAvd {
    pub image: SystemImage,
    pub config: String,
}

/// Choose an image by API/ABI and render a new AVD's config.
///
/// The creation flow in one call: validate the AVD name and RAM, filter the
/// available images (the ABI may be `host`), and generate `config.ini` for the
/// first match. The error names which input failed.
pub fn create_config(
    name: &str,
    images: &[SystemImage],
    api: &str,
    abi: &str,
    ram_mb: u32,
    cores: u32,
    profile: &HardwareProfile,
) -> Result<NewAvd, String> {
    validate_name(name)?;
    validate_ram(ram_mb)?;
    let image = select_image(images, api, abi).cloned().ok_or_else(|| {
        format!(
            "no system image matches API {:?} ABI {:?}",
            api.trim(),
            abi.trim()
        )
    })?;
    let config = config_ini(name, &image, ram_mb, cores, profile);
    Ok(NewAvd { image, config })
}

fn push_entry(text: &mut String, key: &str, value: &str) {
    text.push_str(key);
    text.push('=');
    text.push_str(value);
    text.push('\n');
}

/// Emulator architecture name for an ABI.
fn cpu_arch(abi: &str) -> &str {
    match abi {
        "arm64-v8a" => "arm64",
        "armeabi-v7a" | "armeabi" => "arm",
        "x86_64" => "x86_64",
        "x86" => "x86",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Unique temp directory per test; the process id separates parallel runs.
    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rstudio-avd-{}-{}-{}",
            std::process::id(),
            label,
            unique
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn ini_parsing_skips_comments_and_blanks_and_trims() {
        let ini = parse_ini(
            "# an AVD comment\n\n  target = android-34  \nabi.type=x86_64\n \
             image.sysdir.1=system-images\\android-34\\google_apis\\x86_64\\\n",
        );
        assert_eq!(ini.get("target").map(String::as_str), Some("android-34"));
        assert_eq!(ini.get("abi.type").map(String::as_str), Some("x86_64"));
        assert_eq!(
            ini.get("image.sysdir.1").map(String::as_str),
            Some("system-images\\android-34\\google_apis\\x86_64\\")
        );
    }

    #[test]
    fn ini_values_keep_everything_after_the_first_equals() {
        let ini = parse_ini("hw.gpu.mode=host=gpu\nempty=\nno separator\n");
        assert_eq!(ini.get("hw.gpu.mode").map(String::as_str), Some("host=gpu"));
        assert_eq!(ini.get("empty").map(String::as_str), Some(""));
        assert!(!ini.contains_key("no separator"));
    }

    #[test]
    fn ini_tolerates_a_utf8_bom() {
        let ini = parse_ini("\u{FEFF}target=android-34\n");
        assert_eq!(ini.get("target").map(String::as_str), Some("android-34"));
    }

    #[test]
    fn from_ini_maps_the_known_keys() {
        let ini = parse_ini(
            "target=android-34\nabi.type=x86_64\nimage.sysdir.1=system-images\\android-34\\google_apis\\x86_64\\\nhw.device.name=pixel_7\nhw.ramSize=4096\n",
        );
        let path = Path::new("C:\\avd\\Pixel_7.avd");
        let info = from_ini("Pixel_7", path, &ini);

        assert_eq!(info.name, "Pixel_7");
        assert_eq!(info.path, path);
        assert_eq!(info.target, "android-34");
        assert_eq!(info.abi, "x86_64");
        assert_eq!(
            info.sysdir,
            "system-images\\android-34\\google_apis\\x86_64\\"
        );
        assert_eq!(info.device, "pixel_7");
        assert_eq!(info.ram_mb, Some(4096));
    }

    #[test]
    fn from_ini_defaults_missing_keys() {
        let info = from_ini("Bare", Path::new("bare.avd"), &HashMap::new());
        assert_eq!(info.target, "");
        assert_eq!(info.abi, "");
        assert_eq!(info.sysdir, "");
        assert_eq!(info.device, "");
        assert_eq!(info.ram_mb, None);
    }

    #[test]
    fn ram_accepts_a_suffix_and_rejects_garbage() {
        let with_suffix = parse_ini("hw.ramSize=2048M\n");
        assert_eq!(
            from_ini("a", Path::new("a"), &with_suffix).ram_mb,
            Some(2048)
        );

        let garbage = parse_ini("hw.ramSize=lots\n");
        assert_eq!(from_ini("a", Path::new("a"), &garbage).ram_mb, None);
    }

    #[test]
    fn system_images_scan_api_variant_abi_directories() {
        let sdk = temp_dir("images");
        for relative in [
            "system-images/android-33/google_apis/x86_64",
            "system-images/android-34/google_apis/x86_64",
            "system-images/android-34/google_apis_playstore/arm64-v8a",
        ] {
            fs::create_dir_all(sdk.join(relative)).unwrap();
        }
        // A stray file must not be mistaken for an ABI directory.
        fs::create_dir_all(sdk.join("system-images/android-33/google_apis")).unwrap();
        fs::write(
            sdk.join("system-images/android-33/google_apis/notes.txt"),
            "not an image",
        )
        .unwrap();

        let images = system_images(&sdk);
        let triples: Vec<String> = images
            .iter()
            .map(|image| format!("{}/{}/{}", image.api, image.variant, image.abi))
            .collect();
        assert_eq!(
            triples,
            vec![
                "android-33/google_apis/x86_64",
                "android-34/google_apis/x86_64",
                "android-34/google_apis_playstore/arm64-v8a",
            ]
        );
        assert_eq!(
            images[0].path,
            sdk.join("system-images")
                .join("android-33")
                .join("google_apis")
                .join("x86_64")
        );

        let _ = fs::remove_dir_all(&sdk);
    }

    #[test]
    fn system_images_of_a_missing_sdk_are_empty() {
        let sdk = temp_dir("missing");
        assert!(system_images(&sdk).is_empty());
        let _ = fs::remove_dir_all(&sdk);
    }

    #[test]
    fn hardware_profiles_read_device_entries() {
        let xml = r#"
<devices>
  <!-- geometry can live on a nested skin -->
  <device id="pixel_7" name="Pixel 7">
    <skin id="pixel_7" name="Pixel 7" width="1080" height="2400" density="420"/>
  </device>
  <device id="tablet" name="Tablet" width="1600" height="2560" density="320"/>
  <device id="direct" name="Direct" width="10" height="20" density="30">
    <skin width="1" height="2" density="3"/>
  </device>
  <device id="empty_name" name="">
    <skin width="1" height="1" density="1"/>
  </device>
  <device name="missing id"/>
</devices>
"#;
        let profiles = parse_hardware_profiles(xml);
        assert_eq!(
            profiles,
            vec![
                HardwareProfile {
                    id: "pixel_7".to_string(),
                    name: "Pixel 7".to_string(),
                    width: 1080,
                    height: 2400,
                    density: 420,
                },
                HardwareProfile {
                    id: "tablet".to_string(),
                    name: "Tablet".to_string(),
                    width: 1600,
                    height: 2560,
                    density: 320,
                },
                HardwareProfile {
                    id: "direct".to_string(),
                    name: "Direct".to_string(),
                    width: 10,
                    height: 20,
                    density: 30,
                },
            ]
        );
    }

    #[test]
    fn hardware_profiles_tolerate_quotes_and_truncation() {
        let xml = "<device id='single' name='Single Quote' width='720' height='1280' density='320'";
        let profiles = parse_hardware_profiles(xml);
        // The tag never closes, so there is nothing to read, but it must not panic.
        assert!(profiles.is_empty());

        let truncated = "<device id='cut' name='Cut Off' width='480'><skin width='640'";
        let profiles = parse_hardware_profiles(truncated);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "cut");
        assert_eq!(profiles[0].width, 480);
    }

    #[test]
    fn names_reject_empties_separators_and_foreign_characters() {
        assert!(validate_name("Pixel 7_API.34-x86_64").is_ok());
        assert!(validate_name(&"a".repeat(64)).is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name(&"a".repeat(65)).is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("a\\b").is_err());
        assert!(validate_name("emoji 😀").is_err());
    }

    #[test]
    fn ram_must_fit_the_emulator_range() {
        assert!(validate_ram(256).is_ok());
        assert!(validate_ram(2048).is_ok());
        assert!(validate_ram(8192).is_ok());
        assert!(validate_ram(255).is_err());
        assert!(validate_ram(8193).is_err());
    }

    #[test]
    fn generated_config_contains_the_chosen_values() {
        let image = SystemImage {
            api: "android-34".to_string(),
            variant: "google_apis".to_string(),
            abi: "x86_64".to_string(),
            path: PathBuf::from("C:\\sdk\\system-images\\android-34\\google_apis\\x86_64"),
        };
        let profile = HardwareProfile {
            id: "pixel_7".to_string(),
            name: "Pixel 7".to_string(),
            width: 1080,
            height: 2400,
            density: 420,
        };

        let config = config_ini("Pixel_7_API_34", &image, 2048, 4, &profile);
        let parsed = parse_ini(&config);
        let sysdir = image.path.to_string_lossy().into_owned();

        assert_eq!(
            parsed.get("AvdId").map(String::as_str),
            Some("Pixel_7_API_34")
        );
        assert_eq!(
            parsed.get("avd.ini.displayname").map(String::as_str),
            Some("Pixel_7_API_34")
        );
        assert_eq!(parsed.get("abi.type").map(String::as_str), Some("x86_64"));
        assert_eq!(
            parsed.get("hw.cpu.arch").map(String::as_str),
            Some("x86_64")
        );
        assert_eq!(parsed.get("hw.ramSize").map(String::as_str), Some("2048"));
        assert_eq!(parsed.get("hw.cpu.ncore").map(String::as_str), Some("4"));
        assert_eq!(parsed.get("hw.lcd.width").map(String::as_str), Some("1080"));
        assert_eq!(
            parsed.get("hw.lcd.height").map(String::as_str),
            Some("2400")
        );
        assert_eq!(
            parsed.get("hw.lcd.density").map(String::as_str),
            Some("420")
        );
        assert_eq!(
            parsed.get("hw.device.name").map(String::as_str),
            Some("pixel_7")
        );
        assert_eq!(
            parsed.get("image.sysdir.1").map(String::as_str),
            Some(sysdir.as_str())
        );
        assert!(config.ends_with('\n'));
    }

    #[test]
    fn cpu_arch_follows_the_abi() {
        assert_eq!(cpu_arch("arm64-v8a"), "arm64");
        assert_eq!(cpu_arch("armeabi-v7a"), "arm");
        assert_eq!(cpu_arch("x86"), "x86");
        assert_eq!(cpu_arch("riscv64"), "riscv64");
    }

    fn system_image(api: &str, variant: &str, abi: &str) -> SystemImage {
        SystemImage {
            api: api.to_string(),
            variant: variant.to_string(),
            abi: abi.to_string(),
            path: PathBuf::from(format!("system-images/{api}/{variant}/{abi}")),
        }
    }

    fn sample_images() -> Vec<SystemImage> {
        vec![
            system_image("android-33", "google_apis", "x86_64"),
            system_image("android-34", "google_apis", "arm64-v8a"),
            system_image("android-34", "google_apis", "x86_64"),
            system_image("android-35", "google_apis_playstore", "x86_64"),
        ]
    }

    #[test]
    fn filter_images_matches_api_and_abi() {
        let images = sample_images();
        let paths = |found: Vec<&SystemImage>| -> Vec<String> {
            found
                .iter()
                .map(|image| image.path.to_string_lossy().into_owned())
                .collect()
        };

        assert_eq!(
            paths(filter_images(&images, "34", "x86_64")),
            vec!["system-images/android-34/google_apis/x86_64"]
        );
        // API spellings are equivalent.
        assert_eq!(
            filter_images(&images, "android-34", "x86_64"),
            filter_images(&images, "API 34", "x86_64")
        );
        // One empty filter keeps the other.
        assert_eq!(filter_images(&images, "34", "").len(), 2);
        assert_eq!(filter_images(&images, "", "x86_64").len(), 3);
        assert_eq!(filter_images(&images, "", "").len(), images.len());
        // ABI match is case-insensitive.
        assert_eq!(filter_images(&images, "34", "ARM64-V8A").len(), 1);
    }

    #[test]
    fn host_abi_maps_common_architectures() {
        assert_eq!(host_abi_for("x86_64"), "x86_64");
        assert_eq!(host_abi_for("x86"), "x86");
        assert_eq!(host_abi_for("aarch64"), "arm64-v8a");
        assert_eq!(host_abi_for("arm"), "armeabi-v7a");
        assert_eq!(host_abi_for("riscv64"), "riscv64");
    }

    #[test]
    fn host_alias_selects_the_host_abi() {
        let images = sample_images();
        let host = host_abi();
        assert_eq!(
            filter_images(&images, "34", "host"),
            filter_images(&images, "34", &host)
        );
    }

    #[test]
    fn api_and_abi_lists_are_sorted_and_unique() {
        let images = sample_images();
        assert_eq!(
            api_levels(&images),
            vec!["android-33", "android-34", "android-35"]
        );
        assert_eq!(abis(&images, "34"), vec!["arm64-v8a", "x86_64"]);
        assert_eq!(abis(&images, ""), vec!["arm64-v8a", "x86_64"]);
        assert!(abis(&images, "android-99").is_empty());
    }

    #[test]
    fn select_image_returns_the_first_match() {
        let images = sample_images();
        assert_eq!(
            select_image(&images, "34", "x86_64").map(|image| image.abi.as_str()),
            Some("x86_64")
        );
        assert!(select_image(&images, "99", "").is_none());
    }

    #[test]
    fn create_config_selects_by_api_and_abi() {
        let images = sample_images();
        let profile = HardwareProfile {
            id: "pixel_7".to_string(),
            name: "Pixel 7".to_string(),
            width: 1080,
            height: 2400,
            density: 420,
        };

        let created =
            create_config("Pixel_7_API_34", &images, "34", "x86_64", 2048, 4, &profile).unwrap();
        assert_eq!(created.image.api, "android-34");
        assert_eq!(created.image.abi, "x86_64");
        let parsed = parse_ini(&created.config);
        assert_eq!(parsed.get("abi.type").map(String::as_str), Some("x86_64"));
        assert_eq!(parsed.get("hw.ramSize").map(String::as_str), Some("2048"));

        // The host alias selects a natively runnable image when one exists.
        assert!(create_config("Host", &images, "34", "host", 2048, 2, &profile).is_ok());

        // Nothing matches: the error names both filters.
        let error =
            create_config("Missing", &images, "99", "x86_64", 2048, 2, &profile).unwrap_err();
        assert!(error.contains("99"), "{error}");
        assert!(error.contains("x86_64"), "{error}");

        // Name and RAM are checked before the image.
        assert!(create_config("a/b", &images, "34", "x86_64", 2048, 2, &profile).is_err());
        assert!(create_config("Ok", &images, "34", "x86_64", 100, 2, &profile).is_err());
    }
}
