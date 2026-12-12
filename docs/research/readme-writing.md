# 상용 제품의 README는 어떻게 쓰는가

조사일: 2026-12-12

## 표기

- **[확인]** 해당 저장소의 원문(`gh api`로 받은 README)이나 공식 안내를 직접 읽었다.
- **[코드]** 이 저장소의 파일.
- **[추론]** 위 근거에서 끌어낸 판단.

## 요약

- [확인] 15개 README의 길이는 15줄에서 205줄이고 중앙값은 79줄(약 400단어)이다. README는 설명서가 아니라 입구다. 15개 모두 자세한 내용을 웹사이트, 위키, 다른 문서로 보낸다.
- [확인] 앞부분은 대개 이름, 한 줄 설명(13/15), 배지(11/15), 스크린샷(8/15), 받는 곳(11/15) 순서의 요소로 이루어진다.
- [확인] 받는 곳과 개발 안내가 함께 있으면 받는 곳이 먼저다(해당하는 11개 모두).
- [확인] 빌드 명령을 README에 직접 적은 곳은 3개뿐이고, 9개는 다른 문서로 링크한다.
- [확인] 기능 목록 절은 4/15, 목차는 1/15로 드물다.
- [추론] `one`에는 40~80줄의 한국어 README가 맞다. 배지, 후원, 기여 안내는 뺀다.

## 조사 대상과 표

GitHub 별 5천 개 이상인 저장소의 기본 브랜치 README다. 대부분 최종 사용자용 데스크톱 앱이고, 회사가 만들거나 후원하는 제품을 섞었다. 소스를 공개하지 않는 제품은 Obsidian 하나다.

"그림"은 제품 화면이 보이는 이미지다. 로고, 배지, 아이콘은 세지 않았다. "받기"는 README에서 설치 파일을 받는 곳으로 갈 수 있다는 뜻이다. "빌드"의 "본문"은 명령을 직접 적은 것, "링크"는 다른 문서로 보낸 것이다. "라이선스"는 README 본문에 라이선스를 밝혔는지다. 저장소에 라이선스 파일이 있는지는 따지지 않았다.

| 제품 (원문) | 줄 | 한 줄 설명 | 배지 | 그림 | 받기 | 빌드 | 라이선스 |
|---|---:|:-:|:-:|:-:|:-:|---|:-:|
| [OBS Studio](https://github.com/obsproject/obs-studio/blob/master/README.rst) | 79 | O | O | - | - | 링크 | O |
| [Shotcut](https://github.com/mltframework/shotcut/blob/master/README.md) | 83 | O | O | O | O | 본문 | O |
| [Kdenlive](https://github.com/KDE/kdenlive/blob/master/README.md) | 52 | O | - | - | O | 링크 | - |
| [OpenShot](https://github.com/OpenShot/openshot-qt/blob/develop/README.md) | 159 | O | O | - | O | 본문 | O |
| [HandBrake](https://github.com/HandBrake/HandBrake/blob/master/README.markdown) | 40 | O | O | - | O | 링크 | O |
| [LosslessCut](https://github.com/mifi/lossless-cut/blob/master/README.md) | 118 | O | O | O | O | - | - |
| [Zed](https://github.com/zed-industries/zed/blob/main/README.md) | 50 | O | O | O | O | 링크 | O |
| [VS Code](https://github.com/microsoft/vscode/blob/main/README.md) | 76 | O | O | O | O | 링크 | O |
| [Obsidian releases](https://github.com/obsidianmd/obsidian-releases/blob/master/README.md) | 32 | - | - | - | - | - | - |
| [Bitwarden clients](https://github.com/bitwarden/clients/blob/main/README.md) | 34 | - | O | O | - | 링크 | - |
| [AppFlowy](https://github.com/AppFlowy-IO/AppFlowy/blob/main/README.md) | 168 | O | O | O | O | 링크 | O |
| [Cap](https://github.com/CapSoftware/Cap/blob/main/README.md) (화면 녹화) | 205 | O | O | O | O | 본문 | O |
| [Audacity](https://github.com/audacity/audacity/blob/master/README.md) | 15 | O | O | - | - | 링크 | O |
| [PowerToys](https://github.com/microsoft/PowerToys/blob/main/README.md) | 121 | O | - | - | O | - | - |
| [GitHub Desktop](https://github.com/desktop/desktop/blob/development/README.md) | 121 | O | - | O | O | 링크 | O |

### 제품별 절 순서

- **OBS**: 배지, 소개와 라이선스, 바로가기 링크, 기여, 정적 분석 도구.
- **Shotcut**: 빌드 배지, 제목 한 줄, 스크린샷, 기능·로드맵 링크, 설치, 기여자, 의존성, 라이선스, 빌드, 번역.
- **Kdenlive**: 로고, 소개, 기여(코드 외), 개발자 정보(기술 구성, 시작, 코드 기여, 할 일 찾기).
- **OpenShot**: 소개, 빌드 상태, 기능, 시작, 튜토리얼, 개발자, 문서, 버그 신고, 번역, 의존성, 실행, 웹사이트, 저작권.
- **HandBrake**: 제목과 배지, 소개, 문서 링크, 지원 채널, 기여, 번역, 추가 정보, 감사.
- **LosslessCut**: 아이콘, 한 줄, 배지, 스크린샷, 소개, 목차, 기능, 받기, 지원 형식, 문서, 영상, 소개된 곳, 출처.
- **Zed**: 배지, 한 줄, 스크린샷, 설치, 개발(OS별 링크), 기여, 라이선스, 후원.
- **VS Code**: 배지, 저장소 설명, 제품 소개와 스크린샷과 받기, 기여, 의견, 관련 프로젝트, 내장 확장, 개발 컨테이너, 행동 강령, 라이선스.
- **Obsidian releases**: 저장소의 용도, 플러그인 제출, 정책. 앱 소스가 없는 저장소라고 첫머리에서 밝힌다.
- **Bitwarden**: 제품 이미지, 빌드 배지, 저장소 범위, 관련 프로젝트, 채용, 기여와 보안 신고.
- **AppFlowy**: 제목과 한 줄, 배지, 링크 모음, 스크린샷 8장, 설치, 기술 구성, 개발, 로드맵, 릴리스, 기여, 번역, 커뮤니티, 만든 이유, 라이선스, 감사.
- **Cap**: 로고, 한 줄, 링크 모음, 배지, 대표 이미지, 소개, 장점, 녹화 방식, 데이터 소유, 시작하기, 자체 호스팅, 로컬 개발, 저장소 지도, 분석, 기여, 라이선스.
- **Audacity**: 배지, 한 줄과 웹사이트, 구조 변경 중이라는 상태 공지, 라이선스.
- **PowerToys**: 대표 이미지, 한 줄, 링크 모음, 기능 표, 설치, 새 소식, 로드맵, 커뮤니티, 기여, 행동 강령, 개인정보.
- **GitHub Desktop**: 제목, 소개, 스크린샷, 받는 곳, 맞는 사용자, 문제 신고, 기여, 빌드, 자료, 라이선스.

## 반복되는 구조

위 15개 원문에서 직접 셌다. 애매한 항목(로고만 있는 이미지, 문서 링크 속 다운로드 안내 등)은 판단이 들어갔다.

| 요소 | 개수 | 비고 |
|---|---:|---|
| 문서나 웹사이트 링크 | 15/15 | |
| 제품 한 줄 설명 | 13/15 | 없는 둘은 저장소 범위를 설명한다. |
| 기여 안내 | 13/15 | 없는 곳: Shotcut, Audacity |
| 문의, 버그 신고, 커뮤니티 | 13/15 | 없는 곳: Shotcut, Zed |
| 배지 | 11/15 | 주로 빌드 상태, Discord, 번역, 버전 |
| 받기 | 11/15 | 소스 저장소라서 생략한 곳도 있다. |
| 지원 OS 언급 | 11/15 | |
| 라이선스 | 10/15 | 있으면 대개 끝부분. OBS와 HandBrake는 첫머리에도 적는다. |
| 빌드 링크 | 9/15 | |
| 제품 화면 그림 | 8/15 | |
| 기능 목록 절 | 4/15 | OpenShot, LosslessCut, Cap, PowerToys |
| 빌드 명령 본문 | 3/15 | Shotcut, OpenShot, Cap |
| 목차 | 1/15 | LosslessCut |

상세한 시스템 요구사항은 README 본문보다 링크에 두었다(LosslessCut, PowerToys).

## 공식 안내

- [확인] GitHub 문서는 README에 보통 넣는 것으로 무엇을 하는지, 왜 쓸모 있는지, 시작하는 법, 도움받는 곳, 누가 관리하는지를 든다. 긴 문서는 위키에 두라고 한다. ([About READMEs](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-readmes))
- [확인] 같은 문서에 따르면 GitHub은 제목으로 목차를 자동 생성하고, 500KiB가 넘는 부분은 잘라낸다. 저장소 안 링크와 이미지는 상대 경로를 쓸 수 있다. (같은 URL)
- [확인] Open Source Guides는 네 가지 질문에 답하라고 한다. 무엇을 하는가, 왜 쓸모 있는가, 어떻게 시작하는가, 도움은 어디서 받는가. 아직 쓸 준비가 안 됐거나 기여를 받지 않으면 그렇게 적으라고 한다. 독자는 작성자와 다르다는 말도 인용한다. ([Writing a README](https://opensource.guide/starting-a-project/#writing-a-readme))
- [확인] Google의 문서 지침은 최소한 사용자·팀 문서 링크를 두고, 내용물과 용도, 연락처, 상태, 사용법, 관련 문서를 담거나 가리키라고 한다. 사내 코드 저장소를 염두에 둔 지침이다. ([READMEs](https://github.com/google/styleguide/blob/gh-pages/docguide/READMEs.md))

## 작성 원칙

근거를 붙인 [추론]이다.

1. **첫 문장에서 무엇인지 말한다.** 종류, 대상, 플랫폼을 한 문장에 담는다. 예: [Shotcut](https://github.com/mltframework/shotcut/blob/master/README.md)의 제목, [PowerToys](https://github.com/microsoft/PowerToys/blob/main/README.md)의 첫 문장.
2. **설명 다음에 바로 보여 준다.** 편집기처럼 화면이 곧 제품이면 스크린샷 한 장을 위에 둔다. 예: [LosslessCut](https://github.com/mifi/lossless-cut/blob/master/README.md), [Zed](https://github.com/zed-industries/zed/blob/main/README.md).
3. **쓰는 사람이 먼저, 만드는 사람이 나중이다.** 받기, 실행, 그다음 빌드 순서로 둔다. 예: [GitHub Desktop](https://github.com/desktop/desktop/blob/development/README.md), [Cap](https://github.com/CapSoftware/Cap/blob/main/README.md).
4. **README는 짧게 두고 나머지는 링크한다.** 같은 내용을 두 곳에 두면 어긋난다. [LosslessCut](https://github.com/mifi/lossless-cut/blob/master/README.md)은 기능 요약을 웹사이트와 맞추라는 주석을 원문에 남겼다.
5. **기능은 핵심만 적는다.** LosslessCut은 요약 목록 뒤에 전체 목록을 링크한다. 대조적으로 [OpenShot](https://github.com/OpenShot/openshot-qt/blob/develop/README.md)은 긴 목록을 그대로 둔다.
6. **상태와 한계를 숨기지 않는다.** [Audacity](https://github.com/audacity/audacity/blob/master/README.md)는 구조 변경 중이라고, [Zed](https://github.com/zed-industries/zed/blob/main/README.md)는 웹 버전이 아직 없다고, [Obsidian](https://github.com/obsidianmd/obsidian-releases/blob/master/README.md)은 소스가 없다고 적는다.
7. **배지와 홍보 요소는 공개 저장소용이다.** 빌드 상태, 별, Discord, 후원 배지는 외부 방문자를 향한다. 비공개 저장소에는 보여 줄 대상이 없다.

## `one`에 맞는 README 목차 제안

전제:

- [확인] 저장소는 현재 비공개다(`gh repo view`).
- [코드] 루트에 README와 라이선스 파일이 없고, `Cargo.toml`에 `license` 항목이 없다.
- [코드] 실사용자용 안내는 `packaging/READ-ME.txt`에 이미 있다. Windows 11과 NVIDIA 그래픽카드가 필요하다.
- [코드] `PLAN.md`의 M1 "Windows에서 실행 확인"과 실사용 확인 항목들은 아직 비어 있다.
- [추론] 따라서 README의 독자는 저장소를 여는 개발자(와 코딩 에이전트)다. 사용법은 다시 쓰지 않고 링크한다.

언어는 한국어, 분량은 40~80줄을 제안한다.

1. **`one`** - 한 줄 설명. 유튜브 롱폼용 영상 편집기, Rust, NVIDIA GPU.
2. **스크린샷 1장** - `--shot` 옵션으로 만든다. 결과가 PPM이므로 PNG로 바꿔야 한다. 개인 영상이 보이지 않는 시험 소재를 쓴다.
3. **상태** - 버전은 `CHANGELOG.md` 링크로 대신하고, 확인된 환경과 확인 안 된 환경을 한두 줄로 적는다.
4. **주요 기능** - 4~6줄. 컷 편집, 자막(자동 자막 포함), 소리, 효과·색, 내보내기. 전체는 `CHANGELOG.md`와 `PLAN.md`로 링크한다.
5. **요구 사항** - OS, GPU. 실행용과 빌드용을 나눈다.
6. **사용하기** - zip을 풀어 실행하는 두세 줄과 `packaging/READ-ME.txt` 링크.
7. **빌드** - FFmpeg 9 개발 라이브러리, `scripts/fetch-fonts.sh`, `cargo run --release`, `scripts/check.sh`. 시험에는 `ffmpeg` 명령과 NVIDIA GPU가 필요하다. 앱을 시험 실행할 때는 `ONE_DATA_DIR`를 지정한다.
8. **문서** - `PLAN.md`, `DESIGN.md`, `CHANGELOG.md`, `CLAUDE.md`(구조와 개발 규칙).
9. **라이선스** - 정하지 않았다면 그렇게 적는다. 글꼴 묶음은 남에게 넘기지 않는다는 조건(`packaging/READ-ME.txt`)이 있고, FFmpeg 조건은 배포 전에 다시 확인해야 한다(`PLAN.md` 7장).

넣지 않는 것: 배지, 목차, 후원, 기여 안내, 행동 강령. 저장소를 공개하게 되면 라이선스를 먼저 정하고, 받는 곳(릴리스)과 문의 방법을 더한다.

## 확인하지 못한 것

- GitHub 화면에서 렌더링한 모습은 보지 않았다. "첫 화면에 보이는 것"은 원문의 순서로 판단했다.
- 그림은 LosslessCut, Cap, Bitwarden, PowerToys의 대표 이미지만 열어 봤다. 나머지는 파일 경로와 대체 텍스트로 판단했다.
- README 안의 링크가 살아 있는지, 링크한 문서의 내용이 무엇인지는 확인하지 않았다.
- README 구성이 사용자 수나 설치율에 주는 영향을 보인 자료는 찾지 않았다. 위 원칙은 관찰에서 나온 것이지 효과가 입증된 것이 아니다.
- Screen Studio 등 비공개 상용 편집기의 공개 README는 조사하지 않았다. 표본이 오픈소스에 치우쳐 있다.
- 표본은 임의로 고른 15개라 업계 전체의 비율로 볼 수 없다.
