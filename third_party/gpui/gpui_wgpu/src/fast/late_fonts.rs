use std::{fs, path::PathBuf, pin::Pin, sync::Arc};

use collections::HashMap;
use cosmic_text::{
    FontSystem, Weight,
    fontdb::{Database, FaceInfo, ID, Source},
};
use gpui::{Font, FontId};
use smallvec::SmallVec;

use crate::cosmic_text_system::{CosmicTextSystem, CosmicTextSystemState, LoadedFont};

pub type LateFonts = Pin<Box<dyn Future<Output = Option<FontSystem>> + Send + Sync>>;

#[derive(Default)]
pub(crate) struct State {
    pending: Option<LateFonts>,
    only_starters: bool,
}

impl CosmicTextSystem {
    pub fn with_late_fonts(self, pending: Option<LateFonts>) -> Self {
        self.0.write().late_fonts = State {
            only_starters: pending.is_some(),
            pending,
        };
        self
    }
}

pub(crate) fn install(
    text_system: Arc<CosmicTextSystem>,
) -> Option<Pin<Box<dyn Future<Output = bool>>>> {
    let pending = text_system.0.write().late_fonts.pending.take()?;
    Some(Box::pin(async move {
        let Some(fonts) = pending.await else {
            return false;
        };
        replace(&mut text_system.0.write(), fonts);
        true
    }))
}

fn replace(state: &mut CosmicTextSystemState, mut fonts: FontSystem) {
    let mut moved = HashMap::default();
    for face in state.font_system.db().faces() {
        let loaded = |font: &LoadedFont| font.font.id() == face.id;
        let added = matches!(face.source, Source::Binary(_));
        if added || state.loaded_fonts.iter().any(loaded) {
            let id = same_face(fonts.db(), face)
                .filter(|&id| fonts.get_font(id, Weight::NORMAL).is_some())
                .unwrap_or_else(|| fonts.db_mut().push_face_info(face.clone()));
            moved.insert(face.id, id);
        }
    }
    for loaded in &mut state.loaded_fonts {
        if let Some(&id) = moved.get(&loaded.font.id())
            && let Some(font) = fonts.get_font(id, loaded.instance_weight())
        {
            loaded.font = font;
        }
    }
    state.replace_font_system(fonts);
    state.late_fonts.only_starters = false;
}

fn real_path(face: &FaceInfo) -> Option<PathBuf> {
    match &face.source {
        Source::File(path) | Source::SharedFile(path, _) => fs::canonicalize(path).ok(),
        Source::Binary(_) => None,
    }
}

fn same_face(fonts: &Database, wanted: &FaceInfo) -> Option<ID> {
    let path = real_path(wanted)?;
    fonts
        .faces()
        .find(|face| {
            face.index == wanted.index
                && face.post_script_name == wanted.post_script_name
                && real_path(face).as_ref() == Some(&path)
        })
        .map(|face| face.id)
}

pub(crate) fn or_starter(
    state: &mut CosmicTextSystemState,
    font: &Font,
    found: SmallVec<[FontId; 4]>,
) -> SmallVec<[FontId; 4]> {
    if !found.is_empty() || !state.late_fonts.only_starters {
        return found;
    }
    let mut families = vec![".SystemUIFont".to_owned()];
    let faces = state.font_system.db().faces();
    families.extend(faces.filter_map(|face| Some(face.families.first()?.0.clone())));
    families
        .iter()
        .filter_map(|family| {
            state
                .load_family(family, &font.features, font.fallbacks.as_ref())
                .ok()
        })
        .find(|font_ids| !font_ids.is_empty())
        .unwrap_or(found)
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn starter_font_files(ui_family: &str) -> Vec<PathBuf> {
    use fontconfig::{
        FC_FAMILY, FC_WEIGHT, FC_WEIGHT_BOLD, FC_WEIGHT_REGULAR, Fontconfig, Pattern,
        UnicodeCoverage,
    };
    fn file(pattern: Pattern<'_>) -> Option<PathBuf> {
        pattern.filename().ok().map(PathBuf::from)
    }
    let Some(fontconfig) = Fontconfig::new() else {
        return Vec::new();
    };
    let request = |family: &str, weight: i32| {
        let family = std::ffi::CString::new(family).ok()?;
        let mut pattern = Pattern::new(&fontconfig).ok()?;
        pattern.add_string(FC_FAMILY, &family).ok()?;
        pattern.add_integer(FC_WEIGHT, weight).ok()?;
        Some(pattern)
    };
    let best = |(family, weight): (&str, i32)| -> Option<PathBuf> {
        let mut pattern = request(family, weight)?;
        let matched = pattern.font_match().ok()?;
        file(matched)
    };
    let covering = || -> Option<Vec<PathBuf>> {
        let mut pattern = request("sans-serif", FC_WEIGHT_REGULAR)?;
        let sorted = pattern.sort_fonts(UnicodeCoverage::Trim).ok()?;
        let files = sorted.iter().filter_map(file).collect();
        Some(files)
    };
    let named = [
        (ui_family, FC_WEIGHT_REGULAR),
        (ui_family, FC_WEIGHT_BOLD),
        ("monospace", FC_WEIGHT_REGULAR),
    ];
    let mut files: Vec<PathBuf> = named.into_iter().filter_map(best).collect();
    files.extend(covering().unwrap_or_default());
    files
}
