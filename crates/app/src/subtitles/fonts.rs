//! The fonts offered for subtitles, and the list they are picked from.
use super::*;

/// The downloaded fonts with Korean letters, under their Korean names. Other files go by their own name.
const KOREAN: &[(&str, &str)] = &[
    ("Pretendard-Regular", "프리텐다드"),
    ("Pretendard-SemiBold", "프리텐다드 SemiBold"),
    ("Pretendard-Bold", "프리텐다드 Bold"),
    ("Pretendard-ExtraBold", "프리텐다드 ExtraBold"),
    ("SUIT-Bold", "수트 Bold"),
    ("GmarketSansMedium", "G마켓 산스"),
    ("GmarketSansBold", "G마켓 산스 Bold"),
    ("Paperlogy-7Bold", "페이퍼로지 Bold"),
    ("Paperlogy-9Black", "페이퍼로지 Black"),
    ("SCDreamMedium", "에스코어 드림"),
    ("SCDreamExtraBold", "에스코어 드림 ExtraBold"),
    ("NanumSquareNeoEB", "나눔스퀘어 네오"),
    ("NanumGothicBold", "나눔고딕 Bold"),
    ("NanumMyeongjoBold", "나눔명조 Bold"),
    ("MaruBuri-Bold", "마루 부리"),
    ("RIDIBatang", "리디바탕"),
    ("NanumPen", "나눔손글씨 펜"),
    ("Cafe24Ssurround", "카페24 써라운드"),
    ("Cafe24SsurroundAir", "카페24 써라운드 에어"),
    ("BMJUA", "배민 주아"),
    ("BMDOHYEON", "배민 도현"),
    ("BMHANNAPro", "배민 한나 Pro"),
    ("BMEULJIRO", "배민 을지로"),
    ("BMKIRANGHAERANG", "배민 기랑해랑"),
    ("Jalnan", "여기어때 잘난체"),
    ("TmonMonsori", "티몬 몬소리"),
    ("AggroB", "어그로체"),
    ("CookieRun-Bold", "쿠키런"),
    ("Maplestory-Bold", "메이플스토리"),
    ("DungGeunMo", "둥근모 (도트)"),
    ("TheJamsilBold", "더잠실"),
    ("LINESeedKR-Bold", "라인 시드"),
    ("NEXONLv2Gothic-Bold", "넥슨 Lv.2 고딕"),
    ("KCC-Ganpan", "KCC 간판체"),
    ("GyeonggiTitle-Bold", "경기 제목"),
    ("BlackHanSans-Regular", "검은고딕"),
    ("Gugi-Regular", "구기"),
    ("SongMyung-Regular", "송명"),
    ("EastSeaDokdo-Regular", "동해 독도"),
    ("Gaegu-Bold", "개구"),
    ("SingleDay-Regular", "싱글데이"),
    ("YeonSung-Regular", "연성"),
    ("PoorStory-Regular", "서툰 이야기"),
    ("GowunDodum-Regular", "고운돋움"),
];

/// The downloaded fonts without Korean letters.
const LATIN: &[(&str, &str)] = &[
    ("Anton-Regular", "Anton"),
    ("BebasNeue-Regular", "Bebas Neue"),
    ("Poppins-Bold", "Poppins"),
    ("ArchivoBlack-Regular", "Archivo Black"),
    ("AlfaSlabOne-Regular", "Alfa Slab One"),
    ("AbrilFatface-Regular", "Abril Fatface"),
    ("Bangers-Regular", "Bangers"),
    ("Lobster-Regular", "Lobster"),
    ("Pacifico-Regular", "Pacifico"),
    ("PermanentMarker-Regular", "Permanent Marker"),
    ("PressStart2P-Regular", "Press Start 2P (도트)"),
    ("Creepster-Regular", "Creepster"),
];

pub(super) fn latin_only(font: &str) -> bool {
    let stem = font.rsplit_once('.').map_or(font, |f| f.0);
    LATIN.iter().any(|n| n.0 == stem)
}

fn font_label(font: &str) -> String {
    let file = font.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |f| f.0);
    match KOREAN.iter().chain(LATIN).find(|n| n.0 == stem) {
        Some(n) => n.1.to_owned(),
        None if stem.is_empty() => "기본 글꼴".to_owned(),
        None => stem.to_owned(),
    }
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
fn face_label(ui: &egui::Ui, font: &str) -> egui::RichText {
    let text = egui::RichText::new(font_label(font)).size(15.0);
    let family = face(font);
    match ui.ctx().fonts(|f| f.definitions().families.contains_key(&family)) {
        true => text.family(family),
        false => text,
    }
}

/// The list of fonts, with a way to any other file. Returns the new choice.
pub(crate) fn font_picker(ui: &mut egui::Ui, salt: &str, font: &str) -> Option<String> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.label("글꼴");
        load_faces(ui.ctx(), &[font.to_owned()]);
        egui::ComboBox::from_id_salt(salt)
            .selected_text(face_label(ui, font))
            .width(180.0)
            .height(320.0)
            .show_ui(ui, |ui| {
                let mut names: Vec<String> = std::iter::once(String::new()).chain(one_media::fonts()).collect();
                load_faces(ui.ctx(), &names);
                // Korean ones first: the list is long.
                names.sort_by_key(|n| latin_only(n));
                let mut heading = true;
                for name in names {
                    if heading && latin_only(&name) {
                        heading = false;
                        ui.separator();
                        ui.weak("영문 (한글은 기본 글꼴)");
                    }
                    if ui.selectable_label(name == font, face_label(ui, &name)).clicked() {
                        chosen = Some(name);
                    }
                }
            });
        if ui.button("파일…").on_hover_text("다른 글꼴 파일 고르기").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("글꼴", &["ttf", "otf", "ttc"])
                .pick_file()
        {
            chosen = Some(file.to_string_lossy().into_owned());
        }
    });
    if !font.is_empty() && one_media::font_file(font).is_none() {
        ui.colored_label(Color32::LIGHT_RED, "글꼴 파일이 없어 기본 글꼴로 보입니다");
    }
    chosen.filter(|c| c != font)
}
