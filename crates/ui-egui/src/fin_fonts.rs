//! One bounded installed-font request. The framework retains its script fallbacks.
use std::sync::{Arc, mpsc};

use craft::ui::fonts::FontRef;
use wordcraft_fonts::FontFace;

use crate::theme::UiFontHook;

const MAX_FACES: usize = 2;
const MAX_FACE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Fonts {
    request: Option<mpsc::Receiver<Vec<Arc<FontFace>>>>,
    faces: Vec<Arc<FontFace>>,
    language: Option<String>,
}

impl Fonts {
    pub(crate) fn poll(&mut self, hook: &mut Option<UiFontHook>, ctx: &egui::Context, language: &str) {
        if let Some(start) = hook.take() {
            self.request = Some(start());
        }
        if let Some(request) = &self.request {
            match request.try_recv() {
                Ok(faces) => {
                    self.request = None;
                    self.faces = faces.into_iter().filter(|f| f.data().len() <= MAX_FACE_BYTES).take(MAX_FACES).collect();
                    self.language = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.request = None,
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        if self.faces.is_empty() || self.language.as_deref() == Some(language) {
            return;
        }
        let mut fonts = crate::ui_fonts(crate::i18n::Lang::from_pref(language));
        for (index, face) in self.faces.iter().enumerate() {
            let name = format!("classic-ui-{index}");
            let families = if index == 0 { vec![FontRef::proportional()] } else { vec![FontRef::named("medium"), FontRef::named("semibold")] };
            let mut data = egui::FontData::from_owned(face.data().to_vec());
            data.index = face.index();
            fonts = fonts.app_face(&name, data, &families);
        }
        fonts.install(ctx);
        self.language = Some(language.into());
    }

    pub(crate) fn metrics(&self) -> (bool, usize, usize) {
        (self.request.is_some(), self.faces.len(), self.faces.iter().map(|f| f.data().len()).sum())
    }
}
