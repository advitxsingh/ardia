use std::{
    collections::HashSet,
    mem,
    path::{Path, PathBuf},
};

use cosmic_text::{
    FontSystem,
    fontdb::{Database, ID, Source},
};
use parking_lot::Mutex;

static REPORTED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub fn report(path: &Path) {
    REPORTED.lock().push(path.to_owned());
}

#[derive(Default)]
pub(crate) struct UnreadFonts {
    seen: usize,
    faces: Vec<ID>,
}

impl UnreadFonts {
    pub(crate) fn reload(&mut self, font_system: &mut FontSystem) -> bool {
        self.find_reported(font_system.db());
        let Some(next) = self.faces.first() else {
            return false;
        };
        if !is_readable(font_system.db(), next) {
            self.faces.rotate_left(1);
            return false;
        }
        self.faces
            .retain(|face| !is_readable(font_system.db(), face));
        let locale = font_system.locale().to_owned();
        let database = mem::take(font_system.db_mut());
        *font_system = FontSystem::new_with_locale_and_db(locale, database);
        true
    }

    fn find_reported(&mut self, database: &Database) {
        let reported = REPORTED.lock();
        let mut paths: HashSet<&PathBuf> = reported[self.seen..].iter().collect();
        self.seen = reported.len();
        if paths.is_empty() {
            return;
        }
        for face in database.faces() {
            if let Source::SharedFile(path, _) = &face.source
                && paths.remove(path)
            {
                self.faces.push(face.id);
            }
        }
    }
}

fn is_readable(database: &Database, face: &ID) -> bool {
    database.with_face_data(*face, |font, _| !font.is_empty()) == Some(true)
}
