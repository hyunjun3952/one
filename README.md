<p align="center">
  <img src="assets/icon/one-256.png" width="128" alt="one의 아이콘">
</p>

<h1 align="center">one</h1>

<p align="center">유튜브 롱폼 영상을 위한 영상 편집기. Rust로 만들었다.</p>

<p align="center">
  <a href="#기능">기능</a>&nbsp;·&nbsp;
  <a href="#내보내기">내보내기</a>&nbsp;·&nbsp;
  <a href="#설치">설치</a>&nbsp;·&nbsp;
  <a href="#빌드">빌드</a>&nbsp;·&nbsp;
  <a href="#문서">문서</a>
</p>

<p align="center">
  <img src="docs/screenshot.png" alt="one의 편집 화면: 왼쪽 미디어, 가운데 미리보기, 오른쪽 속성, 아래 타임라인">
</p>

<p align="center"><sub>Windows 11 · NVIDIA 그래픽카드 · 원본 영상은 수정하지 않는다</sub></p>

## 기능

컷을 자르고 자막을 달고 소리를 다듬어 내보내는 일을 한 화면에서 한다. 미리보기와 내보내기는 같은 코드로 그려서 보이는 대로 나온다.

| | |
|---|---|
| **컷 편집** | 다중 트랙, 트랙 잠금, 리플 삭제, 롤·슬립·슬라이드, 마커, 원본에서 구간 넣기, 멀티캠, 바꿀 수 있는 단축키 |
| **자막과 제목** | SRT 가져오기와 내보내기, 음성 인식 자동 자막(whisper.cpp), 대본으로 편집, 하이라이트 추천 |
| **소리** | 믹서, 노이즈 제거, 덕킹, 무음 삭제, -14 LUFS 맞춤, 내레이션 녹음 |
| **효과와 색** | 전환, 키프레임, 속도 변경, 색보정과 LUT, 크로마키, 마스크, 손떨림 보정, 모자이크 따라가기, 사람 배경 제거 |

## 내보내기

| 형식 | 비고 |
|---|---|
| H.264, HEVC | NVENC |
| ProRes | HQ·LT·Proxy. GPU의 Vulkan 인코더로 1080p60이 실시간의 1.6~1.8배 |
| WebM, GIF, MP3, WAV 등 | |

<details>
<summary>Vulkan을 쓸 수 없으면</summary>

ProRes는 프로세서가 인코딩한다. 느리지만 결과는 같고, 내보내기 창과 끝난 뒤의 상태 표시줄이 그 이유를 알려 준다. 프로세서로 인코딩할 때는 LT가 HQ보다 약 1.3배, Proxy가 약 2.5배 빠르다.

</details>

버전별 변화는 [CHANGELOG.md](CHANGELOG.md)에 있다.

## 설치

Windows 배포본(`one-<버전>-windows.zip`)을 전부 풀고 `one.exe`를 실행한다. 첫 사용법과 단축키는 배포본의 [READ-ME.txt](packaging/READ-ME.txt)에 있다.

작업은 `%APPDATA%\one`에 자동 저장된다.

<details>
<summary>요구 사항</summary>

- Windows 11
- NVIDIA 그래픽카드
- AVX2를 지원하는 CPU
- ProRes를 빠르게 내보내려면 Vulkan을 쓸 수 있는 그래픽 드라이버

</details>

## 빌드

Windows 11에서 빌드한다. 먼저 다음을 설치한다.

- [Git](https://git-scm.com/) (스크립트를 돌릴 `sh`가 함께 온다)
- [Rust](https://rustup.rs/) (MSVC 도구 모음)
- Visual Studio Build Tools의 "C++를 사용한 데스크톱 개발"
- [LLVM](https://releases.llvm.org/) (FFmpeg 바인딩을 만드는 데 쓴다)

저장소를 받은 뒤 한 번 설정한다. Git hook을 켜고, FFmpeg 9.1(`ffmpeg-win/`)과 글꼴(`fonts/`)을 받고, `ffmpeg-win`의 `cli`와 `bin`을 사용자 `PATH`에 넣는다. 끝나면 터미널을 새로 연다.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1
cargo run --release -- clip.mkv         # 앱을 열고 파일을 가져온다
```

앱을 시험 삼아 실행할 때는 `ONE_DATA_DIR`를 지정한다. 지정하지 않으면 실제 작업 파일을 열고 자동 저장한다.

```powershell
$env:ONE_DATA_DIR = "$env:TEMP\one-test"; cargo run --release -- clip.mkv
```

변경을 올리기 전에 검사를 돌린다. `one-media` 테스트에는 NVIDIA 그래픽카드가 필요하다.

```powershell
sh scripts/check.sh                     # format, clippy, 테스트
sh scripts/package-windows.sh           # dist/one-<버전>-windows.zip
```

개발은 Windows 11에서 한다. 0.12.0까지는 Linux에서 개발하고 화면을 확인했다.

## 문서

- [PLAN.md](PLAN.md): 목표, 성능 목표, 단계
- [DESIGN.md](DESIGN.md): 화면 규칙
- [CLAUDE.md](CLAUDE.md): 코드 구조와 개발 규칙

## 라이선스

라이선스는 아직 정하지 않았다. 배포본에 들어가는 글꼴은 각 제작자의 조건을 따르며, 글꼴 파일을 따로 팔거나 묶음을 남에게 넘기지 않는다. FFmpeg의 조건은 배포본의 `FFMPEG-LICENSE.txt`에 있다.
