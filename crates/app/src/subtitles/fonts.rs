//! The fonts offered for subtitles, and the list they are picked from.
use super::*;

/// Korean names for the fonts of the program, under the file name without its extension. A font from the
/// system gives its own name, in Korean when it has a Korean one.
const KOREAN: &[(&str, &str)] = &[
    ("Pretendard-Regular", "프리텐다드"),
    ("Pretendard-SemiBold", "프리텐다드 SemiBold"),
    ("Pretendard-Bold", "프리텐다드 Bold"),
    ("Pretendard-ExtraBold", "프리텐다드 ExtraBold"),
];

fn korean_name(stem: &str) -> Option<&'static str> {
    KOREAN.iter().find(|n| n.0.eq_ignore_ascii_case(stem)).map(|n| n.1)
}

/// The name a project's font has on the button: as the list gives it, else the file name.
pub(super) fn font_label(font: &str) -> String {
    let file = font.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |f| f.0);
    if stem.is_empty() {
        return "기본 글꼴".to_owned();
    }
    if let Some(name) = korean_name(stem) {
        return name.to_owned();
    }
    let listed = one_media::font_list();
    let known = listed.iter().find(|i| i.file.eq_ignore_ascii_case(file));
    known.map_or_else(|| stem.to_owned(), |i| i.label.clone())
}

/// The name of a font in the list.
pub(super) fn row_label(info: &one_media::FontInfo) -> String {
    let stem = info.file.rsplit_once('.').map_or(info.file.as_str(), |f| f.0);
    korean_name(stem).map_or_else(|| info.label.clone(), str::to_owned)
}

/// Writing a name in its font loads the whole file into the UI: a big one (a Chinese or Japanese font of
/// tens of megabytes) is not worth it for a row of a list, which then goes in the UI's font.
pub(super) fn writes_in_own_face(size: u64) -> bool {
    size <= 3 << 20
}

/// The egui family that draws with a project's font.
fn face(font: &str) -> egui::FontFamily {
    egui::FontFamily::Name(font.into())
}

/// Gives each font its family, from the next frame on. A file that is no font gets the UI's faces,
/// so that it is not read again every frame.
fn load_faces(ctx: &egui::Context, fonts: &[String]) {
    let new: Vec<&String> = ctx.fonts(|f| {
        let families = &f.definitions().families;
        fonts.iter().filter(|n| !families.contains_key(&face(n))).collect()
    });
    if new.is_empty() {
        return;
    }
    let mut definitions = ctx.fonts(|f| f.definitions().clone());
    let fallback = definitions.families[&egui::FontFamily::Proportional].clone();
    for font in new {
        let mut faces = fallback.clone();
        if let Some(bytes) = one_media::font_bytes(font) {
            let key = format!("face:{font}");
            let data = egui::FontData::from_owned(bytes);
            definitions.font_data.insert(key.clone(), data.into());
            faces.insert(0, key);
        }
        definitions.families.insert(face(font), faces);
    }
    ctx.set_fonts(definitions);
    ctx.request_repaint();
}

/// A font's name, written in that font once it is loaded.
fn face_label(ui: &egui::Ui, font: &str, label: String) -> egui::RichText {
    let text = egui::RichText::new(label).size(15.0);
    let family = face(font);
    match ui.ctx().fonts(|f| f.definitions().families.contains_key(&family)) {
        true => text.family(family),
        false => text,
    }
}

/// The list of fonts, with a way to any other file. `set` takes the new choice, for a file once it was picked.
pub(crate) fn font_picker(
    app: &mut App,
    ui: &mut egui::Ui,
    salt: &str,
    font: &str,
    set: impl FnOnce(&mut App, String) + Send + 'static,
) {
    let mut chosen = None;
    let mut from_file = false;
    ui.horizontal(|ui| {
        ui.label("글꼴");
        load_faces(ui.ctx(), &[font.to_owned()]);
        egui::ComboBox::from_id_salt(salt)
            .selected_text(face_label(ui, font, font_label(font)))
            .width((ui.available_width() - 65.0).clamp(60.0, 180.0))
            .truncate()
            .height(320.0)
            .show_ui(ui, |ui| {
                // The rows in view are written in their own font, loaded together once the list is drawn;
                // the others, and big files, go in the UI's font.
                let list = one_media::font_list();
                let default = (String::new(), "기본 글꼴".to_owned(), 0);
                let rows = std::iter::once(default).chain(list.iter().map(|i| (i.file.clone(), row_label(i), i.size)));
                let mut in_view = Vec::new();
                for (name, label, size) in rows {
                    let row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 22.0));
                    if !name.is_empty() && writes_in_own_face(size) && ui.is_rect_visible(row) {
                        in_view.push(name.clone());
                    }
                    if ui
                        .selectable_label(name == font, face_label(ui, &name, label))
                        .clicked()
                    {
                        chosen = Some(name);
                    }
                }
                load_faces(ui.ctx(), &in_view);
            });
        from_file = ui.button("파일…").on_hover_text("글꼴 파일 선택").clicked();
    });
    if !font.is_empty() && !one_media::font_available(font) {
        ui.colored_label(crate::chrome::DANGER.of(ui.ctx()), "글꼴 파일 없음, 기본 글꼴 사용 중");
    }
    if from_file {
        app.ask_file(
            |dialog| dialog.add_filter("글꼴", &["ttf", "otf", "ttc"]).pick_file(),
            |app, file| set(app, file.to_string_lossy().into_owned()),
        );
    } else if let Some(chosen) = chosen.filter(|c| c != font) {
        set(app, chosen);
    }
}
