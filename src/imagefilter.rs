//! AVD system-image selection for the AVD creation flow.
//!
//! `sdkmanager --list` reports system images as semicolon package ids
//! (`system-images;android-34;google_apis;x86_64`). The creation wizard needs
//! to turn that text into a filterable list: by API level and by ABI, with the
//! host ABI and the plain `google_apis` image preferred as defaults.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// One downloadable or installed system image, as reported by `sdkmanager`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemImage {
    /// API level from the `android-NN` package segment.
    pub api: u32,
    /// Image variant, e.g. `google_apis` or `google_apis_playstore`.
    pub tag: String,
    /// Target ABI, e.g. `x86_64` or `arm64-v8a`.
    pub abi: String,
    /// Local install path when the line carried one, otherwise empty.
    pub path: String,
}

/// Parse the `system-images;...` lines out of `sdkmanager --list` output.
///
/// Header, separator and `Installed packages` lines are ignored, and a package
/// repeated by the tool (available plus installed) is kept once per
/// `(api, tag, abi)` so the wizard does not show duplicates. The first
/// occurrence wins, which keeps the path of the installed copy.
pub fn parse_sdkmanager(text: &str) -> Vec<SystemImage> {
    let mut images: Vec<SystemImage> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        // Blank lines and `-----` separators carry no package id.
        if line.is_empty() || line.starts_with("--") {
            continue;
        }

        // The package id is the first token; anything after it is the path.
        let mut tokens = line.splitn(2, char::is_whitespace);
        let id = tokens.next().unwrap_or("");
        let rest = tokens.next().unwrap_or("").trim();

        let fields: Vec<&str> = id.split(';').collect();
        if fields.len() != 4 || fields[0] != "system-images" {
            continue;
        }
        let Some(api) = fields[1]
            .strip_prefix("android-")
            .and_then(|digits| digits.parse::<u32>().ok())
        else {
            continue;
        };
        let tag = fields[2].to_string();
        let abi = fields[3].to_string();

        // `sdkmanager --list` may append `| version | description` metadata;
        // only the part before the first pipe can be a real path.
        let path = rest.split('|').next().unwrap_or("").trim().to_string();

        // Small lists and few duplicates: a linear scan keeps the order stable
        // and avoids hashing the strings.
        let duplicate = images
            .iter()
            .any(|known| known.api == api && known.tag == tag && known.abi == abi);
        if !duplicate {
            images.push(SystemImage {
                api,
                tag,
                abi,
                path,
            });
        }
    }

    images
}

/// The ABI that runs natively on this host.
///
/// Apple silicon is the only host where `arm64-v8a` is the native choice; an
/// ARM Windows or Linux host still runs the x86_64 images through translation,
/// so it keeps `x86_64`.
pub fn host_abi() -> &'static str {
    if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
        "arm64-v8a"
    } else {
        "x86_64"
    }
}

/// Select images by API level and ABI, best first.
///
/// `api` filters only when set; an empty `abi` means any ABI, otherwise the
/// match is exact and case-insensitive because SDK package ids are lowercase
/// while UI choices may not be. Ordering is API descending, then the host ABI,
/// then tag and ABI so the list is deterministic.
pub fn filter<'a>(images: &'a [SystemImage], api: Option<u32>, abi: &str) -> Vec<&'a SystemImage> {
    let host = host_abi();
    let mut selected: Vec<&SystemImage> = images
        .iter()
        .filter(|image| api.is_none_or(|wanted| image.api == wanted))
        .filter(|image| abi.is_empty() || image.abi.eq_ignore_ascii_case(abi))
        .collect();

    selected.sort_by(|a, b| {
        b.api
            .cmp(&a.api)
            .then_with(|| (a.abi != host).cmp(&(b.abi != host)))
            .then_with(|| a.tag.cmp(&b.tag))
            .then_with(|| a.abi.cmp(&b.abi))
    });
    selected
}

/// Short human-readable name for a system image, e.g.
/// `API 34 - google_apis - x86_64`.
pub fn label(image: &SystemImage) -> String {
    format!("API {} - {} - {}", image.api, image.tag, image.abi)
}

/// The image the wizard should preselect, if any.
///
/// Highest API first, then the host ABI, then the plain `google_apis` variant;
/// the remaining tie-breakers only make the choice deterministic.
pub fn default_choice(images: &[SystemImage]) -> Option<&SystemImage> {
    let host = host_abi();
    images.iter().min_by(|a, b| {
        b.api
            .cmp(&a.api)
            .then_with(|| (a.abi != host).cmp(&(b.abi != host)))
            .then_with(|| (a.tag != "google_apis").cmp(&(b.tag != "google_apis")))
            .then_with(|| a.tag.cmp(&b.tag))
            .then_with(|| a.abi.cmp(&b.abi))
    })
}

/// API levels present in the list, highest first and without repeats.
pub fn available_apis(images: &[SystemImage]) -> Vec<u32> {
    let mut apis: Vec<u32> = images.iter().map(|image| image.api).collect();
    apis.sort_unstable_by(|a, b| b.cmp(a));
    apis.dedup();
    apis
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(api: u32, tag: &str, abi: &str) -> SystemImage {
        SystemImage {
            api,
            tag: tag.to_string(),
            abi: abi.to_string(),
            path: String::new(),
        }
    }

    #[test]
    fn parses_two_system_image_lines() {
        let text = "system-images;android-33;google_apis;x86_64 C:\\sdk\\system-images\\android-33\\google_apis\\x86_64\n\
                    system-images;android-34;google_apis_playstore;arm64-v8a\n";
        let images = parse_sdkmanager(text);
        assert_eq!(images.len(), 2);
        assert_eq!(
            images[0],
            SystemImage {
                api: 33,
                tag: "google_apis".to_string(),
                abi: "x86_64".to_string(),
                path: "C:\\sdk\\system-images\\android-33\\google_apis\\x86_64".to_string(),
            }
        );
        assert_eq!(images[1].api, 34);
        assert_eq!(images[1].tag, "google_apis_playstore");
        assert_eq!(images[1].abi, "arm64-v8a");
        assert_eq!(images[1].path, "");
    }

    #[test]
    fn dedupes_by_api_tag_and_abi() {
        let text = "system-images;android-34;google_apis;x86_64 first-path\n\
                    system-images;android-34;google_apis;x86_64 second-path\n\
                    system-images;android-34;google_apis;arm64-v8a third-path\n";
        let images = parse_sdkmanager(text);
        assert_eq!(images.len(), 2);
        // The first occurrence keeps its path.
        assert_eq!(images[0].path, "first-path");
        assert_eq!(images[1].abi, "arm64-v8a");
    }

    #[test]
    fn skips_headers_separators_and_blank_lines() {
        let text = "Available Packages:\n\
                    Path | Version | Description\n\
                    ------- | ------- | -------\n\
                    Installed packages:\n\
                    \n\
                    --\n";
        assert!(parse_sdkmanager(text).is_empty());
    }

    #[test]
    fn host_abi_matches_the_build_target() {
        let expected = if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
            "arm64-v8a"
        } else {
            "x86_64"
        };
        assert_eq!(host_abi(), expected);
    }

    #[test]
    fn filters_by_api_and_abi_case_insensitively() {
        let images = vec![
            image(33, "google_apis", "x86_64"),
            image(34, "google_apis", "x86_64"),
            image(34, "google_apis", "arm64-v8a"),
            image(34, "google_apis_playstore", "x86_64"),
        ];
        let picked = filter(&images, Some(34), "X86_64");
        assert_eq!(picked.len(), 2);
        assert!(picked
            .iter()
            .all(|image| image.api == 34 && image.abi == "x86_64"));

        // Empty ABI means any ABI; the API filter still applies.
        assert_eq!(filter(&images, Some(34), "").len(), 3);
        assert_eq!(filter(&images, None, "").len(), 4);
    }

    #[test]
    fn sorts_api_desc_then_host_abi_then_tag() {
        let host = host_abi();
        let other = if host == "x86_64" {
            "arm64-v8a"
        } else {
            "x86_64"
        };
        let images = vec![
            image(33, "google_apis", host),
            image(34, "google_apis_playstore", host),
            image(34, "google_apis", other),
            image(34, "google_apis", host),
        ];
        let sorted = filter(&images, None, "");
        let order: Vec<(u32, &str, &str)> = sorted
            .iter()
            .map(|image| (image.api, image.tag.as_str(), image.abi.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                (34, "google_apis", host),
                (34, "google_apis_playstore", host),
                (34, "google_apis", other),
                (33, "google_apis", host),
            ]
        );
    }

    #[test]
    fn labels_an_image() {
        assert_eq!(
            label(&image(34, "google_apis", "x86_64")),
            "API 34 - google_apis - x86_64"
        );
    }

    #[test]
    fn default_choice_prefers_highest_api_host_abi_and_google_apis() {
        let host = host_abi();
        let other = if host == "x86_64" {
            "arm64-v8a"
        } else {
            "x86_64"
        };
        let images = vec![
            image(33, "google_apis", host),
            image(34, "google_apis_playstore", host),
            image(34, "google_apis", other),
            image(34, "google_apis", host),
        ];
        let chosen = default_choice(&images).unwrap();
        assert_eq!(
            (chosen.api, chosen.tag.as_str(), chosen.abi.as_str()),
            (34, "google_apis", host)
        );
    }

    #[test]
    fn available_apis_are_sorted_descending_and_unique() {
        let images = vec![
            image(33, "google_apis", "x86_64"),
            image(34, "google_apis", "x86_64"),
            image(34, "google_apis_playstore", "arm64-v8a"),
            image(30, "google_apis", "x86_64"),
        ];
        assert_eq!(available_apis(&images), vec![34, 33, 30]);
    }

    #[test]
    fn empty_input_yields_empty_results() {
        let images: Vec<SystemImage> = Vec::new();
        assert!(parse_sdkmanager("").is_empty());
        assert!(filter(&images, Some(34), "x86_64").is_empty());
        assert_eq!(default_choice(&images), None);
        assert!(available_apis(&images).is_empty());
    }
}
