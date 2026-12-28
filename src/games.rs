use crate::{graphics::DisplayPreset, resources::CpuProfile};
use featherdroid::Profile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameSlot {
    pub name: &'static str,
    pub package: &'static str,
    pub preset: DisplayPreset,
    pub cpu: CpuProfile,
    pub guest_mib: usize,
}

pub const LITE_GAMES: [GameSlot; 2] = [
    GameSlot {
        name: "Magic Chess: Go Go",
        package: "com.mobilechess.gp",
        preset: DisplayPreset::Balanced,
        cpu: CpuProfile::Balanced,
        guest_mib: 1536,
    },
    GameSlot {
        name: "Seven Knights Idle Adventure",
        package: "com.netmarble.skiagb",
        preset: DisplayPreset::Balanced,
        cpu: CpuProfile::Eco,
        guest_mib: 1536,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub label: String,
    pub package: String,
    pub installed: bool,
    pub third_party: bool,
}

/// Validates an Android application package name (`a.b`, ASCII identifier segments only).
#[must_use]
pub fn is_valid_package(pkg: &str) -> bool {
    if pkg.is_empty() || pkg.len() > 128 {
        return false;
    }
    let mut parts = pkg.split('.');
    let mut count = 0usize;
    for seg in &mut parts {
        let mut chars = seg.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !first.is_ascii_alphabetic() {
            return false;
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        count += 1;
    }
    count >= 2
}

#[must_use]
pub fn is_allowed_in_edition(profile: Profile, package: &str) -> bool {
    match profile {
        Profile::General => is_valid_package(package),
        Profile::Lite => LITE_GAMES.iter().any(|g| g.package == package),
    }
}

#[must_use]
pub fn other_lite_packages(active: &str) -> Vec<&'static str> {
    LITE_GAMES
        .iter()
        .map(|g| g.package)
        .filter(|&p| p != active)
        .collect()
}

/// Builds the launcher list for the chosen edition from the guest's installed packages.
#[must_use]
pub fn library_for_edition(profile: Profile, installed: &[(String, bool)]) -> Vec<AppEntry> {
    match profile {
        Profile::Lite => LITE_GAMES
            .iter()
            .map(|slot| AppEntry {
                label: slot.name.to_owned(),
                package: slot.package.to_owned(),
                installed: installed.iter().any(|(p, _)| p == slot.package),
                third_party: true,
            })
            .collect(),
        Profile::General => {
            let mut out = Vec::new();
            for slot in LITE_GAMES {
                if installed.iter().any(|(p, _)| p == slot.package) {
                    out.push(AppEntry {
                        label: slot.name.to_owned(),
                        package: slot.package.to_owned(),
                        installed: true,
                        third_party: true,
                    });
                }
            }
            for (pkg, third_party) in installed {
                if !is_valid_package(pkg) || out.iter().any(|e| &e.package == pkg) {
                    continue;
                }
                let label = friendly_name(pkg);
                out.push(AppEntry {
                    label,
                    package: pkg.clone(),
                    installed: true,
                    third_party: *third_party,
                });
            }
            out
        }
    }
}

#[must_use]
pub fn friendly_name(pkg: &str) -> String {
    match pkg {
        "com.mobilechess.gp" => "Magic Chess: Go Go".into(),
        "com.netmarble.skiagb" => "Seven Knights Idle Adventure".into(),
        "com.android.settings" => "Settings".into(),
        "com.android.gallery3d" => "Gallery".into(),
        "com.android.contacts" => "Contacts".into(),
        "com.android.camera2" => "Camera".into(),
        "com.android.documentsui" => "Files".into(),
        "com.android.deskclock" => "Clock".into(),
        "com.android.calculator2" => "Calculator".into(),
        "com.android.calendar" => "Calendar".into(),
        _ => pkg
            .rsplit('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(pkg)
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_packages_and_enforces_lite_two_game_policy() {
        assert!(is_valid_package("com.mobilechess.gp"));
        assert!(is_valid_package("com.netmarble.skiagb"));
        assert!(!is_valid_package("single"));
        assert!(!is_valid_package("com.bad;rm -rf /"));
        assert!(!is_valid_package("com..empty"));
        assert!(!is_valid_package("com.123bad"));

        assert!(is_allowed_in_edition(Profile::Lite, "com.mobilechess.gp"));
        assert!(is_allowed_in_edition(Profile::Lite, "com.netmarble.skiagb"));
        assert!(!is_allowed_in_edition(
            Profile::Lite,
            "com.android.settings"
        ));
        assert!(is_allowed_in_edition(
            Profile::General,
            "com.android.settings"
        ));
        assert_eq!(
            other_lite_packages("com.mobilechess.gp"),
            vec!["com.netmarble.skiagb"]
        );

        let installed = vec![
            ("com.android.settings".into(), false),
            ("com.mobilechess.gp".into(), true),
        ];
        let lite = library_for_edition(Profile::Lite, &installed);
        assert_eq!(lite.len(), 2);
        assert!(lite[0].installed);
        assert!(!lite[1].installed);

        let general = library_for_edition(Profile::General, &installed);
        assert_eq!(general.len(), 2);
        assert_eq!(general[0].label, "Magic Chess: Go Go");
        assert_eq!(general[1].label, "Settings");
    }
}
