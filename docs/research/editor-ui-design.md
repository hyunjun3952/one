# 영상 편집기의 화면 설계와 `one` 비교

조사일: 2026-12-12

## 표기

- **[확인]** 해당 페이지를 직접 읽었다.
- **[스니펫]** 검색 결과의 요약과 인용만 봤다. 원문은 열지 못했거나 열지 않았다.
- **[코드]** 저장소의 파일과 줄 번호.
- **[추론]** 위 근거에서 내가 끌어낸 판단.

Adobe 도움말(helpx.adobe.com)은 자동 접근을 거부해(HTTP 403) Premiere 내용은 전부 [스니펫]이다. DaVinci Resolve는 최신 참조 설명서가 아니라 17판 입문서를 읽었다. CapCut은 정식 사용 설명서를 찾지 못해 공식 사이트의 안내 글을 썼다.

## 요약

- 편집기의 화면은 대부분 같은 뼈대다. 왼쪽 위에 미디어, 가운데에 미리보기, 오른쪽에 속성, 아래에 타임라인. `one`도 이 뼈대를 따른다.
- 차이는 작업별 화면 전환, 타임라인 도구 방식, 원본 뷰어 유무에 있다. `one`은 도구를 고르지 않고 마우스 위치와 보조 키로 편집하며, 원본 뷰어와 훑어보기(skimming)가 없다.
- 공통 원칙은 영상이 주인공인 어두운 중립색 화면, 선택에 따라 바뀌는 속성 패널, 작업별 배치, 바꿀 수 있는 단축키, 색에만 기대지 않는 표시다.
- `one`의 가장 뚜렷한 약점은 접근성이다. 주 버튼의 흰 글자 대비가 3.2:1이고, 직접 그린 타임라인에는 접근성 정보가 없다.

## 일반적인 편집기 레이아웃

| 영역 | 역할 | 프로그램별 이름 |
|---|---|---|
| 미디어 | 가져온 파일 정리 | Premiere Project 패널, Resolve media pool, Final Cut sidebar+browser, Kdenlive Project Bin |
| 뷰어 | 원본과 결과 확인 | Premiere Source/Program Monitor, Resolve source/timeline viewer, Kdenlive Clip/Project Monitor |
| 속성 | 선택한 것의 값 | Premiere Properties, Resolve Inspector |
| 타임라인 | 편집 | 모두 화면 아래 |
| 도구 줄 | 자르기, 트림, 삽입 | Resolve는 타임라인 위, CapCut도 타임라인 바로 위, Premiere는 Tools 패널 |

근거는 아래 프로그램별 절에 있다.

## 프로그램별 디자인

### Adobe Premiere Pro (전부 [스니펫])

- 패널 배치를 Workspace라고 부르고, 색·오디오·그래픽 같은 작업별 기본 배치를 제공한다. ([workspaces](https://helpx.adobe.com/premiere/desktop/get-started/tour-the-workspace/what-are-workspaces.html))
- Source Monitor에서 원본을 다듬고 Program Monitor에서 시퀀스를 본다. ([monitors](https://helpx.adobe.com/premiere/desktop/get-started/source-and-program-monitor-adjustments/about-source-monitor-and-program-monitor.html))
- 타임라인은 도구를 골라 쓴다. 선택 V(기본), 면도날 C, 리플 B, 롤링 N, 슬립 Y. 마우스를 올리면 이름과 단축키가 보인다. ([tools](https://helpx.adobe.com/premiere/desktop/get-started/tour-the-workspace/tools-panel-and-options-panel.html), [shortcuts](https://helpx.adobe.com/premiere/desktop/get-started/keyboard-shortcuts/default-keyboard-shortcuts.html))
- Properties 패널(25.0)은 선택한 것에 따라 자주 쓰는 값을 모아 보여 준다. ([properties](https://helpx.adobe.com/africa/premiere/desktop/add-text-images/stylize-text/about-properties-panel.html))
- 화면 테마는 Darkest, Dark, Light이고 대비 높음/낮음을 따로 고른다. 낮은 대비는 내용에 집중하기 위한 것, 높은 대비는 접근성을 위한 것이라고 설명한다. ([appearance](https://helpx.adobe.com/premiere/desktop/get-started/preferences-and-settings/appearance-preferences.html), [Spectrum UI](https://helpx.adobe.com/ie/premiere-pro/using/drover-7-spectrum-ui.html))

Adobe 디자인 시스템 Spectrum:

- 원칙은 Accessible, Scalable, Purposeful이다. "do not use color alone as a method of communication". [확인] ([color system](https://spectrum.adobe.com/page/color-system/))
- 회색은 중립색 계열이고 gray-25, -50, -75를 바탕 층에 쓴다. 중립색을 쓰는 이유는 페이지에 없다. [확인] ([grays](https://spectrum.adobe.com/foundations/color/grays))
- Spectrum 2는 밝기, 대비, 밀도를 사용자가 맞출 수 있게 하는 것을 목표로 한다. [확인] ([introducing Spectrum 2](https://adobe.design/ideas/introducing-spectrum-2))
- 글자 대비 4.5:1, 동작하는 비텍스트 요소 3:1(WCAG AA)을 목표로 한다. [스니펫] ([spectrum.adobe.com](https://spectrum.adobe.com/page/color-system/) 검색 요약)

### DaVinci Resolve ([17판 입문서](https://documents.blackmagicdesign.com/UserManuals/DaVinci-Resolve-17-Beginners-Guide.pdf), [확인])

- 화면 아래 단추로 작업 순서대로 된 page를 바꾼다(Media, Cut, Edit, Fusion, Color, Deliver 등). 순서 설명은 [스니펫]이다.
- 편집 화면이 둘이다. Cut page는 빠른 편집용("Every click or action ... has a direct result"), Edit page는 bins, 타임라인, 원본·타임라인 뷰어를 가진 전통적 배치다.
- Cut page는 타임라인이 둘이다. 위는 전체, 아래는 재생 위치 주변이다. 원본을 한 줄로 이어 훑는 Source Tape가 있다.
- Edit page는 타임라인 위 도구 줄에 편집 도구를 둔다. Blade 모드는 B, 연결 선택은 Cmd-Shift-L(macOS)이다.
- 단축키를 바꿀 수 있고(Keyboard Mapping), JKL 재생을 지원한다. `Workspace > Reset UI Layout`으로 배치를 되돌린다.

### Apple Final Cut Pro

- 주 창은 Libraries sidebar, browser, viewer, timeline이다. [확인] ([interface](https://support.apple.com/guide/final-cut-pro/final-cut-pro-interface-ver92bd100a/mac))
- Magnetic Timeline은 트랙 없는 방식이다. "replaces traditional track-based editing with an intuitive trackless design". [확인] ([magnetic timeline](https://support.apple.com/guide/final-cut-pro/intro-to-the-magnetic-timeline-verb8fcfc133/mac)) 연결 클립이 주 줄거리를 따라 움직인다. [스니펫]
- 훑어보기(skimming)는 마우스를 클립 위로 움직이면 그 지점이 뷰어에 나온다. [확인] ([skim](https://support.apple.com/guide/final-cut-pro/skim-media-vere9ba3609/mac))
- 미리 만든 작업 공간 배치와 저장 기능이 있다. 배치 이름은 확인하지 못했다. [확인] ([workspaces](https://support.apple.com/en-my/guide/final-cut-pro/ver6b3626147/mac))

Apple Human Interface Guidelines [확인]:

- 영상 몰입형 앱은 예외적으로 어두운 화면만 쓸 수 있다. UI가 물러나 미디어에 집중하게 하기 위해서다. 일반 앱은 시스템 설정을 따르라고 한다. ([Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode))
- 대비는 최소 4.5:1, 작은 글자는 7:1을 지향한다. (같은 문서)
- macOS 글자 기본 13pt, 최소 10pt. 컨트롤 기본 28x28pt, 최소 20x20pt. 글자는 200%까지 키울 수 있게 한다. 색만으로 정보를 전하지 않는다. 키보드만으로 쓸 수 있게 한다. ([Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility))
- 강조색은 주 동작처럼 필요한 곳에만 아껴 쓰고, 같은 색에 다른 뜻을 주지 않는다. ([Color](https://developer.apple.com/design/human-interface-guidelines/color))

### CapCut 데스크톱 (공식 사이트 안내 글, [확인])

- 왼쪽 패널에서 미디어와 자막·스티커·효과·전환·필터를 꺼낸다.
- 오른쪽 패널에 고급 기능과 AI 도구가 있다.
- 선택한 클립의 도구는 타임라인 바로 위에 있다. ([how to use CapCut](https://www.capcut.com/resource/how-to-use-capcut))

### 오픈소스

- **Kdenlive**: Clip/Project 두 모니터 [스니펫] ([monitors](https://docs.kdenlive.org/en/user_interface/monitors.html)). Logging, Editing, Audio, Effects, Color 작업 공간 [확인] ([layouts](https://docs.kdenlive.org/en/user_interface/workspace_layouts.html)). 타임라인 도구는 Selection, Razor, Spacer, Slip, Ripple [확인] ([timeline](https://docs.kdenlive.org/en/user_interface/timeline.html)). JKL, I/O 단축키 [스니펫] ([shortcuts](https://docs.kdenlive.org/en/user_interface/shortcuts.html)).
- **Shotcut**: Logging, Editing, FX, Color, Audio, Player 배치 [스니펫] ([user guide](https://www.shotcut.org/stockmedia/Shotcut%20User%20Guide.pdf)). UI 규칙으로 속성은 "이름(오른쪽 정렬), 값, 되돌리기" 3열을 쓴다 [확인] ([UI conventions](https://www.shotcut.org/notes/ui-conventions/)).

## 공통 디자인 원칙

아래는 위 자료를 묶은 것이다. 묶는 방식은 [추론]이다.

1. **영상이 주인공.** 틀은 어둡고 중립적이며 강조색은 적다. 근거: Apple Dark Mode와 Color, Premiere의 낮은 대비 설명. "주변색이 색 판단을 왜곡하지 않게 중립 회색을 쓴다"는 흔한 설명은 이번 1차 자료에서 확인하지 못했다.
2. **공간 배치의 관습.** 미디어, 뷰어, 속성, 타임라인의 자리가 비슷해 옮겨 쓰기 쉽다.
3. **작업별 화면.** Premiere·Kdenlive·Shotcut의 workspace, Resolve의 page.
4. **점진적 공개.** 선택한 것에 맞는 속성만 보이고(Premiere Properties), 접히는 구역을 쓰며(Kdenlive [UI elements](https://docs.kdenlive.org/en/user_interface/ui_elements.html) [확인]), 빠른 화면과 전문 화면을 나눈다(Resolve Cut/Edit).
5. **키보드 중심.** JKL, I/O, 바꿀 수 있는 단축키, 도구 설명에 단축키 표시.
6. **타임라인 관습.** 왼쪽에 트랙 머리(이름, 잠금, 음소거, 숨김), 영상 위·소리 아래, 재생선, 눈금자, 자석 스냅, 영상·소리 연결 선택. 예외는 Final Cut의 트랙 없는 방식이다.
7. **직접 조작과 즉각 반응.** 훑어보기, 끌어 놓기.
8. **접근성.** 대비, 색 이외의 단서, 글자 확대, 키보드 사용, 화면 낭독기.

## `one`과의 비교

화면은 2026-12-12에 개발 PC(Linux, 약 960x1050 창)에서 `--shot`으로 찍어 확인했다. 대상 PC(Windows)에서는 확인하지 않았다.

| 항목 | 일반적인 편집기 | `one` | 근거 [코드] |
|---|---|---|---|
| 배치 | 미디어/뷰어/속성/타임라인 | 같다. 위 메뉴줄, 맨 아래 상태 줄. 좁으면 측면 패널이 줄거나 숨는다 | `crates/app/src/main.rs:931`, `:1030` |
| 뷰어 | 원본+결과 2개가 흔하다 | 결과 하나. 원본에서 구간을 골라 넣는 뷰어가 없다. 파일 통째로 넣고 타임라인에서 자른다 | `main.rs:911`, `media_panel.rs:221` |
| 훑어보기 | Final Cut skimming, Resolve Source Tape | 없다. 카드에 썸네일 한 장과 단추 | `media_panel.rs:221` |
| 작업 공간 | 저장 가능한 배치나 page | 편집, 색, 소리, 미리보기 크게의 고정 4개. 사용자 저장 없음. `보기` 메뉴 안에 있다. 패널 크기와 켬/끔은 기억한다 | `layout.rs:36`, `:267` |
| 타임라인 도구 | 도구 선택(선택, 면도날, 리플...) | 도구 모드 없음. 끝 끌기=트림, Ctrl+끝=롤, Alt+몸통=슬립, Ctrl+몸통=슬라이드. 커서와 손잡이가 알려 준다 | `timeline.rs:804-807` |
| 트랙 | 다중 트랙 | 다중 트랙. 눈·스피커·솔로, 볼륨 바와 레벨 미터, 자막 줄. 트랙 잠금은 화면에서 보지 못했다 | `timeline.rs:981`, 스크린샷 |
| 도구 줄 | 아이콘 위주가 흔하다 [추론] | 이름 붙은 단추. 실행 취소/다시 실행만 그림 | `chrome.rs:558`, `DESIGN.md` 컴포넌트 |
| 속성 패널 | 선택에 따라 변함 | 같다. 접히는 구역을 기억한다. 선택이 없으면 프로젝트 요약 | `inspector.rs:52`, `:120` |
| 첫 사용 | | 빈 미리보기에 다음 할 일 단추 하나. 강점이다 [추론] | `main.rs:834` |
| 단축키 | 바꿀 수 있음, JKL | 같다. 모든 동작에 기본 키, 사용자 변경 저장. `Ctrl+K` 명령 찾기 | `keys.rs:90`, `:170`, `palette.rs` |
| 발견성 | 메뉴, 도구 설명 | 모든 동작이 메뉴에 하나씩, 오른쪽 클릭 메뉴, 비활성 이유 설명 | `chrome.rs:243`, `timeline.rs:391` |
| 색 | 어두운 중립 회색, 밝기 선택 가능(Premiere) | 살짝 푸른 어두운 회색 3단계, 강조색 파랑 하나. 테마 선택 없음 | `chrome.rs:38-46`, `:196`, `DESIGN.md` |
| 글자 | HIG: 13pt 기본, 10pt 최소 | 약 12.5px, 타임라인 10~12px | `DESIGN.md` 글자 |
| 밀도 | 조절을 지향(Spectrum 2) | 위젯 높이 28 고정(HIG macOS 기본과 같은 수치), 트랙 높이만 조절 | `chrome.rs:202`, `layout.rs` `Prefs::row` |

### 접근성 상세

대비는 코드의 색값을 WCAG 상대 휘도 식으로 계산했다. [코드]+계산.

| 조합 | 대비 | 판단 (4.5:1 글자, 3:1 비텍스트) |
|---|---|---|
| 흰 글자 / `ACCENT` (내보내기 단추) | 3.20 | 글자 기준 미달 |
| 메모 글자 / `PANEL` | 5.73 | 통과, 작은 글자 지향 7:1에는 미달 |
| 라벨 글자 / `PANEL` | 9.97 | 통과 |
| 단추 채움 / `PANEL` | 1.25 | 단추 경계가 약하다. 안의 글자나 그림이 구분을 맡는다 [추론] |
| `LINE` / `PANEL` | 1.28 | 장식선으로는 괜찮다 [추론] |
| 흰 글자 / 영상·소리·제목 클립 | 7.35 / 6.51 / 6.32 | 통과 |

- 타임라인은 `painter`로 직접 그리며 `widget_info`나 AccessKit 노드를 넣는 코드가 없다. 화면 낭독기와 키보드 초점 이동은 타임라인의 클립, 트랙 스위치에 닿지 않을 것이다. [추론] 키보드 편집 자체는 단축키로 된다. `eframe` 0.38의 기본 기능에 `accesskit`이 있어 표준 위젯은 노출된다. 낭독기로 시험하지는 않았다.
- 그림만 있는 재생 단추는 글자가 빈 문자열이다(`chrome.rs` `playback_buttons`). 낭독기에 이름이 없을 것이다. [추론]
- egui는 기본으로 `Ctrl +`/`Ctrl -`로 화면 전체를 확대한다(egui 0.38 `gui_zoom.rs`, `Options::zoom_with_keyboard = true`). `one`은 끄지 않는다. 실제 동작과 재실행 후 유지 여부는 확인하지 않았고, 화면이나 메뉴에 안내가 없다.
- 끈 트랙은 붉은 색에 줄까지 그어 색에만 기대지 않는다(`DESIGN.md` 컴포넌트). 영상 클립과 소리 클립은 트랙 이름(V1, A1)과 그림·파형으로도 구분된다.
- `DESIGN.md`의 깊이 표는 포커스를 `ACCENT` 2px이라 적었지만 `theme()`은 `selection.stroke`를 흰색 1px로 둔다(`chrome.rs:216`). egui는 입력칸 포커스에 이 값을 쓰는 것으로 알고 있다. [추론] 화면으로 확인해야 한다.

## 개선 후보 (순위)

순위와 효과는 [추론]이다. 사용자는 한 명이고, 그가 지금 쓰는 편집기를 모른다(`PLAN.md` 8장).

1. **주 버튼 대비 올리기.** 흰 글자가 4.5:1이 되도록 `ACCENT`를 어둡게 하거나 주 버튼 전용 값을 둔다. `DESIGN.md`를 먼저 고친다. 작업이 작다.
2. **UI 크기 조절을 드러내기.** `보기` 메뉴에 확대·축소·원래대로를 두고 값을 저장한다. 먼저 `Ctrl +/-`가 실제로 되는지 확인한다.
3. **원본 훑어보기와 구간 넣기.** 미디어 카드 훑기, 또는 원본 뷰어에서 I/O 후 넣기. 긴 녹화에서 일부만 쓰는 작업이 잦을 때만 값어치가 있다. 사용자에게 먼저 묻는다.
4. **아이콘 단추에 접근성 이름 붙이기.** 타임라인 전체의 AccessKit 지원은 필요한 사람이 생기면 한다.
5. **포커스 표시를 `DESIGN.md`와 맞추기.**
6. **트랙 잠금.** B-roll을 얹을 때 실수가 잦다면 넣는다.

하지 않아도 된다고 보는 것: 밝은 모드(Apple이 영상 앱의 어두운 화면 전용을 인정한다), Resolve식 page, 도킹식 자유 배치, 도구 모드(지금의 보조 키 방식이 더 단순하다).

## 확인하지 못한 것

- Premiere 도움말 원문 전부(403).
- DaVinci Resolve 최신판의 화면. 17판 기준이다.
- Final Cut Pro의 작업 공간 이름, 속성 창 원문.
- CapCut의 정식 설명서. 테마와 단축키 정책.
- 편집기가 중립 회색을 쓰는 이유(색 인지)에 관한 제조사 1차 설명.
- Kdenlive, Shotcut의 현재 색 테마.
- `one`의 Windows 화면, 화면 낭독기 동작, 고배율(DPI)에서의 모습.
