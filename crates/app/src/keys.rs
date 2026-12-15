//! Every keyboard action, its default shortcut, and the user's own shortcuts.
use eframe::egui::{Key, Modifiers};
use std::path::Path;

pub type Shortcut = (Modifiers, Key);

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};

macro_rules! actions {
    ($($action:ident, $label:literal, [$($shortcut:expr),+];)+) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Action { $($action),+ }

        impl Action {
            pub const ALL: &[Action] = &[$(Action::$action),+];

            /// The action a settings file means. The names written are those of `{:?}`, kept by a test.
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $(stringify!($action) => Some(Action::$action),)+ _ => None }
            }

            pub fn label(self) -> &'static str {
                match self { $(Action::$action => $label),+ }
            }

            fn defaults(self) -> &'static [Shortcut] {
                match self { $(Action::$action => &[$($shortcut),+]),+ }
            }
        }
    };
}

actions! {
    PlayPause, "재생, 일시정지", [(NONE, Key::Space)];
    Backward, "거꾸로 재생 (누를수록 빠르게)", [(NONE, Key::J)];
    Stop, "정지", [(NONE, Key::K)];
    Forward, "앞으로 재생 (누를수록 빠르게)", [(NONE, Key::L)];
    StepBack, "한 프레임 뒤로", [(NONE, Key::ArrowLeft)];
    StepForward, "한 프레임 앞으로", [(NONE, Key::ArrowRight)];
    SecondBack, "1초 뒤로", [(SHIFT, Key::ArrowLeft)];
    SecondForward, "1초 앞으로", [(SHIFT, Key::ArrowRight)];
    PreviousCut, "이전 편집점", [(NONE, Key::ArrowUp)];
    NextCut, "다음 편집점", [(NONE, Key::ArrowDown)];
    Home, "처음", [(NONE, Key::Home)];
    End, "끝", [(NONE, Key::End)];
    Split, "자르기", [(NONE, Key::S)];
    TrimStart, "앞 편집점부터 여기까지 잘라 당기기", [(NONE, Key::Q)];
    TrimEnd, "여기부터 다음 편집점까지 잘라 당기기", [(NONE, Key::W)];
    SelectAtPlayhead, "재생 위치의 클립 선택 (다시 누르면 다음 것)", [(NONE, Key::D)];
    RippleDelete, "삭제하고 당기기", [(NONE, Key::Delete), (NONE, Key::Backspace)];
    Delete, "빈자리 남기고 삭제", [(SHIFT, Key::Delete), (SHIFT, Key::Backspace)];
    RippleMarks, "표시 구간 삭제하고 당기기", [(SHIFT, Key::X)];
    CloseGap, "재생 위치의 빈자리 당기기", [(SHIFT, Key::G)];
    SelectAll, "모두 선택", [(CTRL, Key::A)];
    SelectAfter, "재생 위치부터 뒤 모두 선택", [(CTRL_SHIFT, Key::A)];
    Copy, "클립 복사", [(CTRL, Key::C)];
    Paste, "재생 위치에 붙여넣기", [(CTRL, Key::V)];
    Duplicate, "클립 복제", [(CTRL, Key::D)];
    Roll, "가까운 편집점을 여기로 (롤)", [(NONE, Key::E)];
    SlipBack, "슬립 한 프레임 뒤", [(ALT, Key::ArrowLeft)];
    SlipForward, "슬립 한 프레임 앞", [(ALT, Key::ArrowRight)];
    SlideBack, "슬라이드 한 프레임 뒤", [(NONE, Key::Comma)];
    SlideForward, "슬라이드 한 프레임 앞", [(NONE, Key::Period)];
    LayerUp, "위 영상 트랙으로", [(CTRL, Key::ArrowUp)];
    LayerDown, "아래 영상 트랙으로", [(CTRL, Key::ArrowDown)];
    AddVideoTrack, "영상 트랙 추가", [(CTRL_SHIFT, Key::V)];
    AddAudioTrack, "소리 트랙 추가", [(CTRL_SHIFT, Key::B)];
    RemoveEmptyTracks, "빈 트랙 지우기", [(CTRL_SHIFT, Key::D)];
    Link, "선택한 클립 묶기", [(CTRL, Key::L)];
    Unlink, "묶음 풀기", [(CTRL_SHIFT, Key::L)];
    Marker, "마커 넣기, 지우기", [(NONE, Key::M)];
    PreviousMarker, "이전 마커", [(SHIFT, Key::ArrowUp)];
    NextMarker, "다음 마커", [(SHIFT, Key::ArrowDown)];
    ZoomIn, "타임라인 확대", [(NONE, Key::Equals), (NONE, Key::Plus)];
    ZoomOut, "타임라인 축소", [(NONE, Key::Minus)];
    Loop, "구간 반복 재생 (I와 O 사이)", [(SHIFT, Key::L)];
    Guides, "화면 가이드 (3분할, 안전 영역)", [(NONE, Key::G)];
    Snap, "자석 켜기, 끄기 (편집점에 붙기)", [(NONE, Key::N)];
    ZoomFit, "타임라인 전체 보기", [(SHIFT, Key::Z)];
    UiLarger, "화면 글자와 단추 크게", [(CTRL, Key::Equals), (CTRL, Key::Plus)];
    UiSmaller, "화면 글자와 단추 작게", [(CTRL, Key::Minus)];
    UiReset, "화면 크기 원래대로", [(CTRL, Key::Num0)];
    Undo, "실행 취소", [(CTRL, Key::Z)];
    Redo, "다시 실행", [(CTRL, Key::Y), (CTRL_SHIFT, Key::Z)];
    Save, "저장", [(CTRL, Key::S)];
    SaveFrame, "지금 장면을 그림으로 저장", [(CTRL, Key::E)];
    AddSubtitle, "재생 위치에 자막 넣기", [(NONE, Key::T)];
    MarkIn, "내보낼 구간 시작", [(NONE, Key::I)];
    MarkOut, "내보낼 구간 끝", [(NONE, Key::O)];
    ClearMarks, "구간 지우기", [(NONE, Key::X)];
    AddTitle, "재생 위치에 제목 넣기", [(SHIFT, Key::T)];
    AddAdjustment, "재생 위치에 조정 레이어 넣기", [(SHIFT, Key::A)];
    Nest, "선택한 클립을 하나로 중첩", [(CTRL, Key::G)];
    Unnest, "중첩 풀기", [(CTRL_SHIFT, Key::G)];
    OpenSequence, "중첩 시퀀스 열어서 편집", [(CTRL, Key::Enter)];
    CloseSequence, "중첩에서 나가기", [(CTRL, Key::Backspace)];
    Record, "내레이션 녹음 시작, 끝", [(NONE, Key::R)];
    Fullscreen, "전체화면 (Esc로 나가기)", [(NONE, Key::F)];
    Shortcuts, "단축키 목록", [(NONE, Key::F1)];
    Palette, "명령 찾기", [(CTRL, Key::K)];
    OpenSource, "원본 보기 (선택한 클립의 파일)", [(NONE, Key::V)];
    InsertSource, "원본 구간을 재생 위치에 넣기", [(NONE, Key::B)];
    AppendSource, "원본 구간을 끝에 붙이기", [(NONE, Key::A)];
    CloseSource, "원본 보기 닫기", [(NONE, Key::Escape)];
    MakeMulticam, "선택한 녹화로 멀티캠 만들기 (소리로 맞춤)", [(CTRL_SHIFT, Key::M)];
    Angle1, "재생 위치부터 1번 각도", [(NONE, Key::Num1)];
    Angle2, "재생 위치부터 2번 각도", [(NONE, Key::Num2)];
    Angle3, "재생 위치부터 3번 각도", [(NONE, Key::Num3)];
    Angle4, "재생 위치부터 4번 각도", [(NONE, Key::Num4)];
    Angle5, "재생 위치부터 5번 각도", [(NONE, Key::Num5)];
    Angle6, "재생 위치부터 6번 각도", [(NONE, Key::Num6)];
    Angle7, "재생 위치부터 7번 각도", [(NONE, Key::Num7)];
    Angle8, "재생 위치부터 8번 각도", [(NONE, Key::Num8)];
    Angle9, "재생 위치부터 9번 각도", [(NONE, Key::Num9)];
    WholeAngle1, "이 구간 전체를 1번 각도로", [(CTRL, Key::Num1)];
    WholeAngle2, "이 구간 전체를 2번 각도로", [(CTRL, Key::Num2)];
    WholeAngle3, "이 구간 전체를 3번 각도로", [(CTRL, Key::Num3)];
    WholeAngle4, "이 구간 전체를 4번 각도로", [(CTRL, Key::Num4)];
    WholeAngle5, "이 구간 전체를 5번 각도로", [(CTRL, Key::Num5)];
    WholeAngle6, "이 구간 전체를 6번 각도로", [(CTRL, Key::Num6)];
    WholeAngle7, "이 구간 전체를 7번 각도로", [(CTRL, Key::Num7)];
    WholeAngle8, "이 구간 전체를 8번 각도로", [(CTRL, Key::Num8)];
    WholeAngle9, "이 구간 전체를 9번 각도로", [(CTRL, Key::Num9)];
}

/// The multicam angle actions in number order: cut at the playhead, then change a whole part.
pub const ANGLES: [Action; 9] = [
    Action::Angle1,
    Action::Angle2,
    Action::Angle3,
    Action::Angle4,
    Action::Angle5,
    Action::Angle6,
    Action::Angle7,
    Action::Angle8,
    Action::Angle9,
];
pub const WHOLE_ANGLES: [Action; 9] = [
    Action::WholeAngle1,
    Action::WholeAngle2,
    Action::WholeAngle3,
    Action::WholeAngle4,
    Action::WholeAngle5,
    Action::WholeAngle6,
    Action::WholeAngle7,
    Action::WholeAngle8,
    Action::WholeAngle9,
];

impl Action {
    /// The angle (0 is the first) of a multicam action, and whether it changes the whole part.
    pub fn angle(self) -> Option<(usize, bool)> {
        let cut = ANGLES.iter().position(|&a| a == self).map(|n| (n, false));
        cut.or_else(|| WHOLE_ANGLES.iter().position(|&a| a == self).map(|n| (n, true)))
    }
}

/// One spelling per key press: Windows and Linux report Ctrl as both `ctrl` and `command`.
fn plain(m: Modifiers) -> Modifiers {
    Modifiers {
        alt: m.alt,
        shift: m.shift,
        command: m.ctrl || m.command,
        ..Modifiers::NONE
    }
}

const FILE: &str = "keys.txt";

/// "Ctrl+Shift+Z" and back.
pub fn name(shortcut: Shortcut) -> String {
    shortcut_text(shortcut, shortcut.1.name())
}

fn shortcut_text((m, _): Shortcut, key: &str) -> String {
    let mut s = String::new();
    for (on, part) in [(m.command || m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
        if on {
            s.push_str(part);
        }
    }
    s + key
}

/// What a person reads on a button or in a tooltip: the keys that egui names in words show as the sign.
pub fn shown(shortcut: Shortcut) -> String {
    let sign = match shortcut.1 {
        Key::Equals => "=",
        Key::Plus => "+",
        Key::Minus => "-",
        Key::Comma => ",",
        Key::Period => ".",
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        _ => return name(shortcut),
    };
    shortcut_text(shortcut, sign)
}

fn parse(s: &str) -> Option<Shortcut> {
    let mut m = Modifiers::NONE;
    let mut rest = s;
    for (part, modifier) in [("Ctrl+", CTRL), ("Alt+", ALT), ("Shift+", SHIFT)] {
        if let Some(r) = rest.strip_prefix(part) {
            rest = r;
            m |= modifier;
        }
    }
    Some((m, Key::from_name(rest)?))
}

pub struct Keymap {
    bindings: Vec<(Action, Shortcut)>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            bindings: Action::ALL
                .iter()
                .flat_map(|&a| a.defaults().iter().map(move |&s| (a, s)))
                .collect(),
        }
    }
}

impl Keymap {
    pub fn of(&self, action: Action) -> Vec<Shortcut> {
        self.bindings.iter().filter(|b| b.0 == action).map(|b| b.1).collect()
    }

    /// The one shortcut of `action` from now on. Whatever had it before loses it.
    pub fn bind(&mut self, action: Action, (modifiers, key): Shortcut) {
        let shortcut = (plain(modifiers), key);
        self.bindings.retain(|b| b.0 != action && b.1 != shortcut);
        self.bindings.push((action, shortcut));
    }

    /// In the order to test them: a shortcut with Shift or Alt also matches without, so those go first.
    pub fn by_specificity(&self) -> Vec<(Action, Shortcut)> {
        let mut all = self.bindings.clone();
        all.sort_by_key(|(_, (m, _))| std::cmp::Reverse(m.shift as u8 + m.alt as u8 + (m.command || m.ctrl) as u8));
        all
    }

    /// One line per action, so an action added later gets its default.
    pub fn load(data: &Path) -> Self {
        let mut keys = Self::default();
        let Ok(text) = std::fs::read_to_string(data.join(FILE)) else {
            return keys;
        };
        for line in text.lines() {
            let Some((action, list)) = line.split_once('=') else {
                continue;
            };
            let Some(action) = Action::from_name(action) else {
                continue;
            };
            keys.bindings.retain(|b| b.0 != action);
            for s in list.split_whitespace().filter_map(parse) {
                // A key the file gives away leaves whatever had it by default.
                keys.bindings.retain(|b| b.1 != s);
                keys.bindings.push((action, s));
            }
        }
        keys
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        let text: String = Action::ALL
            .iter()
            .map(|&a| {
                let list: Vec<String> = self.of(a).into_iter().map(name).collect();
                format!("{a:?}={}\n", list.join(" "))
            })
            .collect();
        std::fs::create_dir_all(data)?;
        std::fs::write(data.join(FILE), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_a_settings_file_may_hold_still_finds_its_action() {
        // Settings files keep these. Renaming an action must keep its old name working: do not edit them away.
        const RELEASED: &str = "PlayPause Backward Stop Forward StepBack StepForward SecondBack SecondForward PreviousCut \
         NextCut Home End Split TrimStart TrimEnd SelectAtPlayhead RippleDelete Delete RippleMarks \
         CloseGap SelectAll SelectAfter Copy Paste Duplicate Roll SlipBack SlipForward SlideBack \
         SlideForward LayerUp LayerDown AddVideoTrack AddAudioTrack RemoveEmptyTracks Link Unlink \
         Marker PreviousMarker NextMarker ZoomIn ZoomOut Loop Guides Snap ZoomFit UiLarger UiSmaller \
         UiReset Undo Redo Save SaveFrame AddSubtitle MarkIn MarkOut ClearMarks AddTitle \
         AddAdjustment Nest Unnest OpenSequence CloseSequence Record Fullscreen Shortcuts Palette \
         OpenSource InsertSource AppendSource CloseSource MakeMulticam Angle1 Angle2 Angle3 Angle4 \
         Angle5 Angle6 Angle7 Angle8 Angle9 WholeAngle1 WholeAngle2 WholeAngle3 WholeAngle4 \
         WholeAngle5 WholeAngle6 WholeAngle7 WholeAngle8 WholeAngle9";
        for name in RELEASED.split_whitespace() {
            assert!(Action::from_name(name).is_some(), "{name}");
        }
    }

    #[test]
    fn signs_show_as_signs_but_are_saved_by_name() {
        assert_eq!(shown((NONE, Key::Equals)), "=");
        assert_eq!(shown((CTRL_SHIFT, Key::Minus)), "Ctrl+Shift+-");
        assert_eq!(shown((NONE, Key::Comma)), ",");
        assert_eq!(shown((NONE, Key::Space)), "Space");
        assert_eq!(shown((CTRL, Key::K)), "Ctrl+K");
        assert_eq!(shown((NONE, Key::ArrowLeft)), "←");
        assert_eq!(shown((NONE, Key::ArrowRight)), "→");
        assert_eq!(shown((NONE, Key::ArrowUp)), "↑");
        assert_eq!(shown((Modifiers::SHIFT, Key::ArrowDown)), "Shift+↓");
        assert_eq!(name((NONE, Key::Equals)), "Equals");
        assert_eq!(parse(&name((NONE, Key::Equals))), Some((NONE, Key::Equals)));
    }

    #[test]
    fn a_changed_shortcut_is_kept_and_takes_the_key_from_others() {
        let dir = crate::tests::support::data_dir("keymap");
        std::fs::create_dir_all(&dir).unwrap();
        let mut keys = Keymap::default();
        let s = (Modifiers::NONE, Key::S);
        assert_eq!(keys.of(Action::Split), [s]);
        keys.bind(Action::Marker, s);
        assert_eq!((keys.of(Action::Marker), keys.of(Action::Split)), (vec![s], vec![]));
        keys.save(&dir).unwrap();
        assert_eq!(Keymap::load(&dir).of(Action::Marker), [s]);
        assert!(
            Keymap::load(&dir).of(Action::Split).is_empty(),
            "an emptied action stays empty"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ctrl_as_the_window_reports_it_is_the_same_key() {
        let mut keys = Keymap::default();
        let pressed = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        keys.bind(Action::Marker, (pressed, Key::Z));
        assert!(keys.of(Action::Undo).is_empty());
    }

    #[test]
    fn every_default_shortcut_is_used_once() {
        let keys = Keymap::default();
        let all: Vec<_> = Action::ALL.iter().flat_map(|&a| keys.of(a)).collect();
        for (i, s) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(s), "{s:?}");
        }
        assert!(Action::ALL.iter().all(|&a| !keys.of(a).is_empty()));
    }
}
