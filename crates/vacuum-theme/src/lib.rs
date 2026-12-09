// SPDX-FileCopyrightText: 2026 Mohamed Hammad <Mohamed.Hammad@SpacecraftSoftware.org>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Vacuum's colors: the Steelbore palette family (The Steelbore Standard §11)
//! and the system-theme resolution that picks one member of it (§11.6).
//!
//! Vacuum does not choose its own colors. The operating system declares a
//! theme by slug: Steelbore OS Bravais exports `SPACECRAFT_THEME` and renders
//! `/etc/steelbore/theme.toml`, and `theme set <slug>` changes both. Vacuum
//! resolves that slug to the §11.1 role tokens. The color values come from the
//! vendored copy of the family's canonical contract
//! (`assets/steelbore.toml`, copied byte-for-byte from the
//! `steelbore-color-palette` skill), never from the OS and never retyped here
//! (§11.4).
//!
//! Resolution has two stages (§11.6.3). Stage 1 picks a base palette, and
//! stage 2 picks a variant of it, so an accessibility signal chooses a
//! sibling and never changes the palette:
//!
//! | Stage 1, base palette                    | Stage 2, variant overlay                       |
//! |------------------------------------------|------------------------------------------------|
//! | 1. `--theme` / config `[theme] name`     | 1. a pinned `-high-contrast` / mono slug       |
//! | 2. per-user declaration's `active`       | 2. no color (`NO_COLOR`, `--no-color`) ⇒ mono  |
//! | 3. `SPACECRAFT_THEME`                    | 3. §18.1 accessible mode ⇒ high contrast       |
//! | 4. system declaration's `active`         | 4. the declaration's `high-contrast` ⇒ ditto   |
//! | 5. platform light/dark (GUI only; N/A)   | 5. the base palette itself                     |
//! | 6. Vacuum's palette, `steelbore`         |                                                |
//!
//! This is the Standard v2.17 order: the per-user file outranks the variable,
//! which the OS exports from its system selection. Only the source that
//! decided stage 1, and only sources 1 to 3, may pin a variant. A palette
//! with no high-contrast sibling (Solarized, mono) gets `steelbore-mono`
//! from signals 3 and 4.
//!
//! An unusable slug is skipped and resolution falls one source lower; it is
//! never fatal, so a typo in `/etc` cannot leave Vacuum without colors.
//!
//! Rust guideline compliant 2026-05-18

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;

/// The family's canonical contract, vendored from `steelbore-color-palette`.
const CONTRACT: &str = include_str!("../assets/steelbore.toml");

/// Vacuum's own palette (§11.4): it declares no alternate, so Modern.
pub const PROJECT_THEME: &str = "steelbore";

/// Suffix of every accessibility sibling (§11.1.1).
const HIGH_CONTRAST_SUFFIX: &str = "-high-contrast";

/// The embedded contract could not be read. Only a corrupt vendored file
/// causes this; a unit test parses the file on every build.
#[derive(Debug, thiserror::Error)]
#[error("the vendored Steelbore palette contract is invalid: {0}")]
pub struct ThemeError(#[from] toml::de::Error);

/// The parsed family contract: every theme, plus the §11.6 resolution data.
#[derive(Debug, Clone)]
pub struct Registry {
    themes: BTreeMap<String, toml::Table>,
    family: Vec<String>,
    fidelity: Vec<String>,
    mono: String,
    env_var: String,
    system_file: PathBuf,
    user_file: String,
}

#[derive(Deserialize)]
struct Contract {
    meta: Meta,
    resolution: ResolutionPaths,
    themes: BTreeMap<String, toml::Table>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Meta {
    palette_family: Vec<String>,
    fidelity_palettes: Vec<String>,
    mono_theme: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ResolutionPaths {
    env_var: String,
    system_file: PathBuf,
    user_file: String,
}

impl Registry {
    /// Parse the vendored contract.
    pub fn embedded() -> Result<Self, ThemeError> {
        let contract: Contract = toml::from_str(CONTRACT)?;
        Ok(Self {
            themes: contract.themes,
            family: contract.meta.palette_family,
            fidelity: contract.meta.fidelity_palettes,
            mono: contract.meta.mono_theme,
            env_var: contract.resolution.env_var,
            system_file: contract.resolution.system_file,
            user_file: contract.resolution.user_file,
        })
    }

    /// The environment variable that carries a theme slug (`SPACECRAFT_THEME`).
    pub fn env_var(&self) -> &str {
        &self.env_var
    }

    /// The system declaration file (`/etc/steelbore/theme.toml`).
    pub fn system_file(&self) -> &Path {
        &self.system_file
    }

    /// The per-user declaration file, expanded from `get`: the contract names
    /// it under `$XDG_CONFIG_HOME`, which falls back to `$HOME/.config`.
    pub fn user_file(&self, get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        // The XDG spec says a relative base directory is invalid and ignored.
        let config_home = get("XDG_CONFIG_HOME")
            .filter(|dir| Path::new(dir).is_absolute())
            .or_else(|| {
                get("HOME")
                    .filter(|home| !home.is_empty())
                    .map(|home| format!("{home}/.config"))
            })?;
        Some(PathBuf::from(
            self.user_file.replace("$XDG_CONFIG_HOME", &config_home),
        ))
    }

    /// Every slug that resolves from any source: the conforming palettes, their
    /// high-contrast siblings, and mono. The §11.5 fidelity palettes are left
    /// out because only `--theme` and the config file may name them.
    pub fn selectable(&self) -> Vec<String> {
        let mut slugs: Vec<String> = Vec::new();
        for palette in &self.family {
            for slug in [palette.clone(), format!("{palette}{HIGH_CONTRAST_SUFFIX}")] {
                if self.themes.contains_key(&slug) {
                    slugs.push(slug);
                }
            }
        }
        slugs.push(self.mono.clone());
        slugs
    }

    /// The §11.5 fidelity palettes: registered for interoperability, not
    /// conforming, and selectable only with `--theme` or the config file.
    pub fn fidelity(&self) -> &[String] {
        &self.fidelity
    }

    /// Whether `slug` may decide stage 1 from a source of this rank. Fidelity
    /// palettes resolve only from the command line or the config (§11.6.3).
    fn usable(&self, slug: &str, explicit: bool) -> bool {
        self.selectable().iter().any(|known| known == slug)
            || (explicit && self.fidelity.iter().any(|known| known == slug))
    }

    /// The theme named `slug`, if the contract defines it.
    pub fn theme(&self, slug: &str) -> Option<Theme> {
        self.themes
            .get(slug)
            .map(|table| Theme::from_table(slug, table))
    }

    /// The high-contrast sibling of `base`, or mono where none exists (the
    /// §11.5 fidelity palettes, whose rules name mono as their accessible path).
    fn high_contrast_of(&self, base: &str) -> String {
        let sibling = format!("{base}{HIGH_CONTRAST_SUFFIX}");
        if self.themes.contains_key(&sibling) {
            sibling
        } else {
            self.mono.clone()
        }
    }
}

/// One resolved theme: the eleven §11.1 role tokens as terminal colors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    slug: String,
    /// The canvas under every surface.
    pub background: Color,
    /// Elevated panels. A fill, never a text color.
    pub surface: Color,
    /// Wells. A fill, never a text color.
    pub surface_alt: Color,
    /// Body text.
    pub foreground: Color,
    /// Primary accent and active readout.
    pub accent: Color,
    /// Structure, links, and secondary readouts.
    pub structure: Color,
    /// Success and safe status.
    pub success: Color,
    /// Error status.
    pub error: Color,
    /// Warning and attention.
    pub warning: Color,
    /// The focus indicator.
    pub focus: Color,
    /// Borders.
    pub border: Color,
    /// Mono marks focus with reverse video rather than a hue.
    reverse_focus: bool,
    /// The contract measures `accent` below 4.5:1 on the canvas, so it is
    /// restricted to large text, icons, and non-text UI (§11.0.1).
    accent_restricted: bool,
}

impl Default for Theme {
    /// Vacuum's own palette, with no overlay: what silence at every source
    /// resolves to.
    fn default() -> Self {
        Registry::embedded()
            .ok()
            .and_then(|registry| registry.theme(PROJECT_THEME))
            .unwrap_or_else(|| Self::from_table(PROJECT_THEME, &toml::Table::new()))
    }
}

impl Theme {
    /// Read a theme table, filling roles a palette omits from their closest
    /// relative: Classic keeps a six-role contract (§11.2) and mono has no
    /// surfaces.
    fn from_table(slug: &str, table: &toml::Table) -> Self {
        let raw = |role: &str| table.get(role).and_then(toml::Value::as_str);
        let color = |role: &str| raw(role).map(parse_color);
        let background = color("background").unwrap_or(Color::Reset);
        let foreground = color("foreground").unwrap_or(Color::Reset);
        let accent = color("accent").unwrap_or(foreground);
        let surface = color("surface").unwrap_or(background);
        let structure = color("structure")
            .or_else(|| color("info"))
            .unwrap_or(accent);
        let error = color("error").unwrap_or(foreground);
        let success = color("success").unwrap_or(foreground);
        Self {
            slug: slug.to_owned(),
            background,
            surface,
            surface_alt: color("surface-alt").unwrap_or(surface),
            foreground,
            accent,
            structure,
            success,
            error,
            warning: color("warning").unwrap_or(error),
            focus: color("focus").unwrap_or(success),
            border: color("border").unwrap_or(structure),
            reverse_focus: raw("focus") == Some("reverse-video"),
            accent_restricted: measured_below(table, "accent", TEXT_FLOOR),
        }
    }

    /// The accent for ordinary text. A palette whose accent the contract
    /// measures below the 4.5:1 text floor on its canvas (Steelbore Blue's
    /// Electric Blue, 3.91:1) keeps it for borders and marks only; its text
    /// falls back to the foreground.
    pub fn accent_text(&self) -> Color {
        if self.accent_restricted {
            self.foreground
        } else {
            self.accent
        }
    }

    /// The theme's slug, e.g. `steelbore-blackpinkpanther-high-contrast`.
    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// Body text on the canvas: the style every surface starts from.
    pub fn base(&self) -> Style {
        Style::new().bg(self.background).fg(self.foreground)
    }

    /// The selected row. Inverting body text keeps its measured contrast on
    /// every palette; mono uses reverse video so the terminal's own colors
    /// carry it.
    pub fn highlight(&self) -> Style {
        if self.reverse_focus {
            Style::new().add_modifier(Modifier::REVERSED)
        } else {
            Style::new().bg(self.foreground).fg(self.background)
        }
    }
}

/// A contract color: `#RRGGBB`, or one of mono's 4-bit ANSI names.
fn parse_color(value: &str) -> Color {
    let rgb = value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6)
        .and_then(|hex| u32::from_str_radix(hex, 16).ok());
    if let Some(rgb) = rgb {
        let [_, r, g, b] = rgb.to_be_bytes();
        return Color::Rgb(r, g, b);
    }
    match value {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "white" => Color::Gray,
        "bright-white" => Color::White,
        // "default", "reverse-video", and anything unknown: the terminal's own.
        _ => Color::Reset,
    }
}

/// WCAG 2.2 SC 1.4.3 floor for normal-size text.
const TEXT_FLOOR: f64 = 4.5;

/// Whether the contract's `contrast.vs-background` entry for `role`, written
/// as `"N:1"`, is below `floor`. A missing or unreadable entry is not.
fn measured_below(table: &toml::Table, role: &str, floor: f64) -> bool {
    table
        .get("contrast")
        .and_then(|c| c.get("vs-background"))
        .and_then(|c| c.get(role))
        .and_then(toml::Value::as_str)
        .and_then(|ratio| ratio.split(':').next())
        .and_then(|n| n.trim().parse::<f64>().ok())
        .is_some_and(|n| n < floor)
}

/// Where the base palette came from (stage 1), highest source first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaseSource {
    /// `--theme` (§11.6.3 source 1).
    Flag,
    /// `[theme] name` in Vacuum's config file (source 1).
    Config,
    /// The `active` key of the per-user declaration at this path (source 2).
    UserDeclaration(PathBuf),
    /// `SPACECRAFT_THEME` (source 3).
    Env,
    /// The `active` key of the system declaration at this path (source 4).
    SystemDeclaration(PathBuf),
    /// Nothing usable was declared: Vacuum's own palette.
    Default,
}

impl fmt::Display for BaseSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flag => f.write_str("--theme"),
            Self::Config => f.write_str("config file"),
            Self::Env => f.write_str("SPACECRAFT_THEME"),
            Self::UserDeclaration(path) | Self::SystemDeclaration(path) => {
                write!(f, "{}", path.display())
            }
            Self::Default => f.write_str("default"),
        }
    }
}

/// Which variant the overlay chose (stage 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// The stage-1 slug already named a variant.
    Pinned,
    /// Color is off (`NO_COLOR`, `--no-color`, `--color never`): mono.
    NoColor,
    /// §18.1 accessible mode: the high-contrast sibling.
    Accessible,
    /// The declaration file asked for high contrast.
    DeclaredHighContrast,
    /// No overlay: the base palette itself.
    Base,
}

impl fmt::Display for Variant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pinned => "pinned",
            Self::NoColor => "no color",
            Self::Accessible => "accessible mode",
            Self::DeclaredHighContrast => "declared high contrast",
            Self::Base => "none",
        })
    }
}

/// A slug that was named but could not be used, so resolution fell through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The source that named it.
    pub source: BaseSource,
    /// The slug as written.
    pub slug: String,
}

/// What the caller already knows; everything else is read from the
/// environment and the declaration files.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// `--theme <slug>`.
    pub flag: Option<String>,
    /// `[theme] name` from the config file.
    pub config: Option<String>,
    /// Color is off for this run.
    pub no_color: bool,
    /// §18.1 accessible mode is on.
    pub accessible: bool,
}

/// The outcome of §11.6.3 resolution, with its provenance for `--verbose`.
#[derive(Debug, Clone)]
pub struct Resolution {
    /// The theme to render with.
    pub theme: Theme,
    /// The stage-1 palette slug.
    pub base: String,
    /// What decided the base palette.
    pub source: BaseSource,
    /// What the overlay did.
    pub variant: Variant,
    /// Slugs that were named but unusable, highest source first.
    pub skipped: Vec<Skipped>,
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (from {}", self.theme.slug(), self.source)?;
        if self.base != self.theme.slug() {
            write!(f, "; base: {}", self.base)?;
        }
        if self.variant != Variant::Base {
            write!(f, "; variant: {}", self.variant)?;
        }
        f.write_str(")")
    }
}

/// The `[theme]` keys of one declaration file (§11.6.4).
#[derive(Debug, Default, Deserialize)]
struct Declaration {
    #[serde(default)]
    theme: DeclaredTheme,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct DeclaredTheme {
    active: Option<String>,
    high_contrast: Option<bool>,
}

/// Resolve the theme for this run.
///
/// `get` reads an environment variable and `read` reads a file; both are
/// injected so tests need neither a real environment nor `/etc`. A file that
/// is missing or malformed declares nothing.
pub fn resolve(
    registry: &Registry,
    inputs: &Inputs,
    get: impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> Option<String>,
) -> Resolution {
    // §11.6.4: a missing or malformed file declares nothing.
    let load = |path: PathBuf| {
        let text = read(&path)?;
        let parsed: Declaration = toml::from_str(&text).ok()?;
        Some((path, parsed.theme))
    };
    let user = registry.user_file(&get).and_then(load);
    let system = load(registry.system_file().to_path_buf());

    // Stage 1, highest first (§11.6.3, Standard v2.17): in-app selection, the
    // per-user `active`, `SPACECRAFT_THEME`, the system `active`, the default.
    // Source 5 (platform color scheme) is graphical only. Each entry records
    // whether fidelity slugs are allowed (source 1 only) and whether the source
    // may pin a variant (sources 1 to 3 only).
    let mut candidates: Vec<(BaseSource, String, bool, bool)> = Vec::new();
    if let Some(slug) = &inputs.flag {
        candidates.push((BaseSource::Flag, slug.clone(), true, true));
    }
    if let Some(slug) = &inputs.config {
        candidates.push((BaseSource::Config, slug.clone(), true, true));
    }
    if let Some((path, slug)) = user
        .as_ref()
        .and_then(|(path, declared)| Some((path, declared.active.as_ref()?)))
    {
        let source = BaseSource::UserDeclaration(path.clone());
        candidates.push((source, slug.clone(), false, true));
    }
    if let Some(slug) = get(registry.env_var()) {
        candidates.push((BaseSource::Env, slug, false, true));
    }
    if let Some((path, slug)) = system
        .as_ref()
        .and_then(|(path, declared)| Some((path, declared.active.as_ref()?)))
    {
        let source = BaseSource::SystemDeclaration(path.clone());
        candidates.push((source, slug.clone(), false, false));
    }

    let mut skipped = Vec::new();
    let mut chosen = None;
    for (source, slug, explicit, pins) in candidates {
        let slug = slug.trim().to_owned();
        if slug.is_empty() {
            continue;
        }
        if registry.usable(&slug, explicit) {
            chosen = Some((source, slug, pins));
            break;
        }
        skipped.push(Skipped { source, slug });
    }
    let (source, picked, pins) =
        chosen.unwrap_or((BaseSource::Default, PROJECT_THEME.to_owned(), false));

    // A slug that already names a variant belongs to its base palette. It is
    // a pin, outranking every overlay, only from sources 1 to 3; from the
    // system declaration it names the palette and the overlay still runs.
    let (base, named_variant) = if picked == registry.mono {
        (picked.clone(), true)
    } else if let Some(base) = picked.strip_suffix(HIGH_CONTRAST_SUFFIX) {
        (base.to_owned(), true)
    } else {
        (picked.clone(), false)
    };
    let pinned = named_variant && pins;

    // Every key but `active` merges: the per-user file over the system file.
    let declared_high_contrast = [&user, &system]
        .into_iter()
        .flatten()
        .find_map(|(_, declared)| declared.high_contrast)
        .unwrap_or(false);
    let (slug, variant) = if pinned {
        (picked, Variant::Pinned)
    } else if inputs.no_color {
        (registry.mono.clone(), Variant::NoColor)
    } else if inputs.accessible {
        (registry.high_contrast_of(&base), Variant::Accessible)
    } else if declared_high_contrast {
        (
            registry.high_contrast_of(&base),
            Variant::DeclaredHighContrast,
        )
    } else {
        (base.clone(), Variant::Base)
    };

    // Every slug reaching here names a theme in the contract; the fallback
    // only guards a contract edit that broke that, and is Vacuum's palette.
    let theme = registry.theme(&slug).unwrap_or_default();
    Resolution {
        theme,
        base,
        source,
        variant,
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ratatui::style::Color;

    use super::{BaseSource, Inputs, Registry, Resolution, Variant, resolve};

    const SYSTEM: &str = "/etc/steelbore/theme.toml";
    const USER: &str = "/home/u/.config/steelbore/theme.toml";

    fn run(inputs: &Inputs, env: &[(&str, &str)], files: &[(&str, &str)]) -> Resolution {
        let registry = Registry::embedded().expect("vendored contract parses");
        let get = |var: &str| {
            env.iter()
                .chain(&[("HOME", "/home/u")])
                .find(|(name, _)| *name == var)
                .map(|(_, value)| (*value).to_owned())
        };
        let read = |path: &Path| {
            files
                .iter()
                .find(|(name, _)| Path::new(name) == path)
                .map(|(_, text)| (*text).to_owned())
        };
        resolve(&registry, inputs, get, read)
    }

    #[test]
    fn contract_parses_and_registers_the_set() {
        let registry = Registry::embedded().expect("vendored contract parses");
        let selectable = registry.selectable();
        // §11.6.1: twenty-one registered themes, plus Classic and its sibling.
        assert_eq!(selectable.len(), 23);
        for slug in &selectable {
            assert!(registry.theme(slug).is_some(), "{slug} has no theme table");
        }
        assert_eq!(registry.env_var(), "SPACECRAFT_THEME");
    }

    #[test]
    fn silence_is_the_project_palette() {
        let resolved = run(&Inputs::default(), &[], &[]);
        assert_eq!(resolved.theme.slug(), "steelbore");
        assert_eq!(resolved.source, BaseSource::Default);
        assert_eq!(resolved.variant, Variant::Base);
        // Void Navy canvas, read from the contract.
        assert_eq!(resolved.theme.background, Color::Rgb(0, 0, 0x27));
    }

    #[test]
    fn stage_one_order() {
        let system = (SYSTEM, "[theme]\nactive = \"tokyonight\"\n");
        let user = (USER, "[theme]\nactive = \"steelbore-blue\"\n");
        let env = [("SPACECRAFT_THEME", "steelbore-blackpinkpanther")];
        // System file alone; the variable beats it.
        assert_eq!(run(&Inputs::default(), &[], &[system]).base, "tokyonight");
        let resolved = run(&Inputs::default(), &env, &[system]);
        assert_eq!(resolved.base, "steelbore-blackpinkpanther");
        assert_eq!(resolved.source, BaseSource::Env);
        // The per-user file beats the variable (Standard v2.17).
        let resolved = run(&Inputs::default(), &env, &[system, user]);
        assert_eq!(resolved.base, "steelbore-blue");
        assert_eq!(resolved.source, BaseSource::UserDeclaration(USER.into()));
        // The flag beats everything.
        let inputs = Inputs {
            flag: Some("steelbore-green".to_owned()),
            ..Inputs::default()
        };
        let resolved = run(&inputs, &env, &[system, user]);
        assert_eq!(resolved.base, "steelbore-green");
        assert_eq!(resolved.source, BaseSource::Flag);
    }

    #[test]
    fn only_sources_one_to_three_pin_a_variant() {
        let both = Inputs {
            no_color: true,
            ..Inputs::default()
        };
        let user = [(USER, "[theme]\nactive = \"tokyonight-high-contrast\"\n")];
        let resolved = run(&both, &[], &user);
        assert_eq!(resolved.theme.slug(), "tokyonight-high-contrast");
        assert_eq!(resolved.variant, Variant::Pinned);
        // From the system file the slug names the palette; no color still wins.
        let system = [(SYSTEM, "[theme]\nactive = \"tokyonight-high-contrast\"\n")];
        let resolved = run(&both, &[], &system);
        assert_eq!(resolved.base, "tokyonight");
        assert_eq!(resolved.theme.slug(), "steelbore-mono");
        assert_eq!(resolved.variant, Variant::NoColor);
    }

    #[test]
    fn user_declaration_beats_system_key_by_key() {
        let files = [
            (
                SYSTEM,
                "[theme]\nactive = \"tokyonight\"\nhigh-contrast = true\n",
            ),
            (USER, "[theme]\nactive = \"steelbore-blue\"\n"),
        ];
        let resolved = run(&Inputs::default(), &[], &files);
        assert_eq!(resolved.base, "steelbore-blue");
        // `high-contrast` comes from the system file: the user file is silent.
        assert_eq!(resolved.theme.slug(), "steelbore-blue-high-contrast");
        assert_eq!(resolved.variant, Variant::DeclaredHighContrast);
    }

    #[test]
    fn unusable_slugs_fall_through_without_failing() {
        let env = [("SPACECRAFT_THEME", "no-such-theme")];
        let files = [(SYSTEM, "this is not toml [")];
        let resolved = run(&Inputs::default(), &env, &files);
        assert_eq!(resolved.theme.slug(), "steelbore");
        assert_eq!(resolved.skipped.len(), 1);
        assert_eq!(resolved.skipped[0].slug, "no-such-theme");
    }

    #[test]
    fn fidelity_palettes_only_from_the_command_line_or_config() {
        let env = [("SPACECRAFT_THEME", "solarized-dark")];
        assert_eq!(run(&Inputs::default(), &env, &[]).base, "steelbore");
        let inputs = Inputs {
            flag: Some("solarized-dark".to_owned()),
            accessible: true,
            ..Inputs::default()
        };
        // No high-contrast sibling exists, so accessible mode means mono.
        assert_eq!(run(&inputs, &[], &[]).theme.slug(), "steelbore-mono");
    }

    #[test]
    fn overlay_order() {
        let env = [("SPACECRAFT_THEME", "steelbore-blackpinkpanther")];
        let accessible = Inputs {
            accessible: true,
            ..Inputs::default()
        };
        assert_eq!(
            run(&accessible, &env, &[]).theme.slug(),
            "steelbore-blackpinkpanther-high-contrast"
        );
        // No color outranks accessible mode.
        let both = Inputs {
            accessible: true,
            no_color: true,
            ..Inputs::default()
        };
        let resolved = run(&both, &env, &[]);
        assert_eq!(resolved.theme.slug(), "steelbore-mono");
        assert_eq!(resolved.variant, Variant::NoColor);
        // A pinned variant outranks both.
        let pinned = [("SPACECRAFT_THEME", "tokyonight-high-contrast")];
        let resolved = run(&both, &pinned, &[]);
        assert_eq!(resolved.theme.slug(), "tokyonight-high-contrast");
        assert_eq!(resolved.base, "tokyonight");
        assert_eq!(resolved.variant, Variant::Pinned);
    }

    #[test]
    fn relative_xdg_config_home_is_ignored() {
        let registry = Registry::embedded().expect("vendored contract parses");
        let get = |dir: &'static str| {
            move |var: &str| match var {
                "XDG_CONFIG_HOME" => Some(dir.to_owned()),
                "HOME" => Some("/home/u".to_owned()),
                _ => None,
            }
        };
        assert_eq!(registry.user_file(get("config")), Some(USER.into()));
        assert_eq!(
            registry.user_file(get("/x")),
            Some("/x/steelbore/theme.toml".into())
        );
    }

    #[test]
    fn restricted_accent_is_not_used_for_text() {
        let blue = Inputs {
            flag: Some("steelbore-blue".to_owned()),
            ..Inputs::default()
        };
        let theme = run(&blue, &[], &[]).theme;
        assert_eq!(theme.accent_text(), theme.foreground);
        let theme = run(&Inputs::default(), &[], &[]).theme;
        assert_eq!(theme.accent_text(), theme.accent);
    }

    #[test]
    fn verbose_report_names_the_replaced_base() {
        let env = [("SPACECRAFT_THEME", "tokyonight")];
        let off = Inputs {
            no_color: true,
            ..Inputs::default()
        };
        assert_eq!(
            run(&off, &env, &[]).to_string(),
            "steelbore-mono (from SPACECRAFT_THEME; base: tokyonight; variant: no color)"
        );
    }

    #[test]
    fn classic_fills_the_roles_it_lacks() {
        let inputs = Inputs {
            flag: Some("steelbore-classic".to_owned()),
            ..Inputs::default()
        };
        let theme = run(&inputs, &[], &[]).theme;
        // Structure falls back to Classic's info token; surfaces to the canvas.
        assert_eq!(theme.structure, Color::Rgb(0x8B, 0xE9, 0xFD));
        assert_eq!(theme.surface, theme.background);
        assert_eq!(theme.warning, theme.error);
    }

    #[test]
    fn mono_defers_to_the_terminal() {
        let inputs = Inputs {
            no_color: true,
            ..Inputs::default()
        };
        let theme = run(&inputs, &[], &[]).theme;
        assert_eq!(theme.background, Color::Reset);
        assert_eq!(theme.error, Color::Red);
        assert_eq!(
            theme.highlight(),
            ratatui::style::Style::new().add_modifier(ratatui::style::Modifier::REVERSED)
        );
    }
}
