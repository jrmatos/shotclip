//! Font database for annotation text: the bundled fonts, optionally plus system fonts.

use cosmic_text::{FontSystem, SwashCache, fontdb};

use super::{Bundled, FontRef};

impl Bundled {
    pub const ALL: [Bundled; 4] = [Bundled::Inter, Bundled::Mono, Bundled::Serif, Bundled::Hand];

    /// Family name as registered in fontdb.
    pub fn family(self) -> &'static str {
        match self {
            Bundled::Inter => "Inter",
            Bundled::Mono => "JetBrains Mono",
            Bundled::Serif => "Source Serif 4",
            Bundled::Hand => "Caveat",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Bundled::Inter => "Inter",
            Bundled::Mono => "JetBrains Mono",
            Bundled::Serif => "Source Serif",
            Bundled::Hand => "Caveat (handwriting)",
        }
    }

    fn files(self) -> [&'static [u8]; 2] {
        macro_rules! f {
            ($n:literal) => {
                include_bytes!(concat!("../../assets/fonts/", $n)) as &[u8]
            };
        }
        match self {
            Bundled::Inter => [f!("Inter-Regular.otf"), f!("Inter-Bold.otf")],
            Bundled::Mono => [
                f!("JetBrainsMono-Regular.ttf"),
                f!("JetBrainsMono-Bold.ttf"),
            ],
            Bundled::Serif => [f!("SourceSerif4-Regular.ttf"), f!("SourceSerif4-Bold.ttf")],
            Bundled::Hand => [f!("Caveat-Regular.ttf"), f!("Caveat-Bold.ttf")],
        }
    }
}

impl FontRef {
    pub fn family(&self) -> &str {
        match self {
            FontRef::Bundled(b) => b.family(),
            FontRef::System(name) => name,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            FontRef::Bundled(b) => b.label(),
            FontRef::System(name) => name,
        }
    }
}

pub struct Fonts {
    pub system: FontSystem,
    pub cache: SwashCache,
    /// Sorted, de-duplicated system families (excludes the bundled ones).
    families: Vec<String>,
}

impl Fonts {
    /// Bundled fonts only: deterministic, used by tests.
    #[cfg(test)]
    pub fn bundled_only() -> Self {
        Self::build(false)
    }

    /// Bundled fonts plus everything installed on the system.
    pub fn with_system() -> Self {
        Self::build(true)
    }

    fn build(system: bool) -> Self {
        let mut db = fontdb::Database::new();
        for b in Bundled::ALL {
            for data in b.files() {
                db.load_font_data(data.to_vec());
            }
        }
        let bundled: Vec<&str> = Bundled::ALL.iter().map(|b| b.family()).collect();
        let mut families = vec![];
        if system {
            db.load_system_fonts();
            families = db
                .faces()
                .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
                .filter(|n| !bundled.contains(&n.as_str()) && !n.starts_with('.'))
                .collect();
            families.sort_by_key(|f| f.to_lowercase());
            families.dedup();
        }
        let locale = std::env::var("LANG")
            .ok()
            .and_then(|l| l.split('.').next().map(|s| s.replace('_', "-")))
            .filter(|l| !l.is_empty() && l != "C")
            .unwrap_or_else(|| "en-US".into());
        Self {
            system: FontSystem::new_with_locale_and_db(locale, db),
            cache: SwashCache::new(),
            families,
        }
    }

    pub fn system_families(&self) -> &[String] {
        &self.families
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_family_names_resolve() {
        let fonts = Fonts::bundled_only();
        let db = fonts.system.db();
        for b in Bundled::ALL {
            let found = db
                .faces()
                .any(|f| f.families.iter().any(|(n, _)| n == b.family()));
            assert!(
                found,
                "bundled family {:?} not registered as {:?}",
                b,
                b.family()
            );
        }
    }
}
