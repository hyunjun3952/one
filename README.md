<p align="center">
  <img src="assets/icon/one-256.png" width="128" alt="one의 아이콘">
</p>

<h1 align="center">one</h1>

<p align="center">유튜브 롱폼 영상을 위한 가볍고 빠른 편집기. Rust로 만들었다.</p>

<p align="center">
  <a href="#시작하기">시작하기</a>&nbsp;·&nbsp;
  <a href="#기능">기능</a>&nbsp;·&nbsp;
  <a href="#내보내기">내보내기</a>&nbsp;·&nbsp;
  <a href="#성능">성능</a>&nbsp;·&nbsp;
  <a href="#빌드">빌드</a>&nbsp;·&nbsp;
  <a href="#문서">문서</a>
</p>

<p align="center">
  <img src="docs/screenshot.png" alt="one의 편집 화면: 왼쪽 미디어, 가운데 미리보기, 오른쪽 속성, 아래 타임라인">
</p>

<p align="center"><sub>Windows 11 · NVIDIA 그래픽카드</sub></p>

긴 녹화 영상을 자르고, 자막을 달고, 소리를 다듬어 내보내는 일에 맞췄다. 디코딩과 인코딩은 그래픽카드(NVDEC, NVENC)가 맡는다. 원본 파일은 수정하지 않고, 작업은 자동 저장되며, 모든 편집은 실행 취소가 된다. 미리보기와 내보내기는 같은 코드로 그려서 보이는 대로 나온다.

## 시작하기

Windows 배포본(`one-<버전>-windows.zip`)을 전부 풀고 `one.exe`를 실행한다. 실행이 막히면 "추가 정보" 후 "실행"을 누른다.

1. 녹화 파일을 창에 끌어다 놓는다. 첫 영상은 타임라인에 바로 올라간다.
2. 눈금을 눌러 위치를 옮기고, `S`로 자르고, 필요 없는 조각을 눌러 `Delete`로 지운다.
3. "내보내기"를 눌러 저장한다. 기본은 MP4이고, 창에서 다른 형식을 고를 수 있다.

단축키는 배포본의 [READ-ME.txt](packaging/READ-ME.txt)에 있고, 앱 안에서 바꿀 수 있다. 작업은 `%APPDATA%\one`에 저장된다.

<details>
<summary>요구 사항</summary>

- Windows 11
- NVIDIA 그래픽카드
- AVX2를 지원하는 CPU
- ProRes를 빠르게 내보내려면 Vulkan을 쓸 수 있는 그래픽 드라이버

AV1과 H.264 10bit 원본은 그래픽카드가 디코딩하지 못하는 경우가 있어, 프록시로 바꿔서 편집한다.

</details>

## 기능

| | |
|---|---|
| **컷 편집** | 다중 트랙, 트랙 잠금, 리플 삭제, 롤·슬립·슬라이드, 마커, 원본에서 구간 넣기, 멀티캠 |
| **자막과 제목** | SRT 가져오기와 내보내기, 음성 인식 자동 자막(whisper.cpp), 대본으로 편집, 하이라이트 추천 |
| **소리** | 믹서, 노이즈 제거, 덕킹, 무음 삭제, -14 LUFS 맞춤, 내레이션 녹음 |
| **효과와 색** | 전환, 키프레임, 속도 변경, 색보정과 LUT, 크로마키, 마스크, 손떨림 보정, 모자이크 따라가기, 사람 배경 제거 |

## 내보내기

| 형식 | 비고 |
|---|---|
| H.264, HEVC | NVENC |
| ProRes | HQ·LT·Proxy. 그래픽카드의 Vulkan 인코더를 쓴다 |
| WebM, GIF, MP3, WAV 등 | |

Vulkan을 쓸 수 없으면 ProRes는 프로세서가 인코딩한다. 느리지만 결과는 같고, 이유는 내보내기 창과 상태 표시줄이 알려 준다.

## 성능

개발 PC(i5-8500, RAM 16GB, RTX 3060)에서 2026-12-17에 쟀다. 조건은 [PLAN.md](PLAN.md)의 3장에 있고, `sh scripts/bench.sh`로 다시 잰다.

| 항목 | 결과 |
|---|---|
| 빈 프로젝트의 메모리 | 190MB |
| 1080p60 재생 | 컷을 넘어도 프레임 드롭 0 |
| 타임라인 탐색 (프록시) | 중앙값 8ms |
| 1080p60 H.264 내보내기 | 실시간의 3.6배 |
| 4K 원본을 1080p로 내보내기 | 실시간의 2.1배 |
| 1080p60 ProRes 내보내기 | 실시간의 1.5배 |

## 빌드

Windows 11에서 빌드한다. 먼저 [Git](https://git-scm.com/)(스크립트용 `sh`가 함께 온다), [Rust](https://rustup.rs/)(MSVC), Visual Studio Build Tools의 "C++를 사용한 데스크톱 개발", [LLVM](https://releases.llvm.org/)을 설치한다. 그 뒤 한 번 설정하면 Git hook, FFmpeg 9.1, 글꼴이 준비되고 `PATH`가 잡힌다. 끝나면 터미널을 새로 연다.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1
cargo run --release -- clip.mkv         # 앱을 열고 파일을 가져온다
```

시험 삼아 실행할 때는 `ONE_DATA_DIR`를 지정한다. 지정하지 않으면 실제 작업 파일을 열고 자동 저장한다.

```powershell
$env:ONE_DATA_DIR = "$env:TEMP\one-test"; cargo run --release -- clip.mkv
```

변경을 올리기 전에는 검사를 돌린다. `one-media` 테스트에는 NVIDIA 그래픽카드가 필요하다.

```powershell
sh scripts/check.sh                     # format, clippy, 테스트
sh scripts/package-windows.sh           # dist/one-<버전>-windows.zip
```

## 문서

- [PLAN.md](PLAN.md): 목표, 성능 목표, 단계
- [DESIGN.md](DESIGN.md): 화면 규칙
- [CLAUDE.md](CLAUDE.md): 코드 구조와 개발 규칙
- [CHANGELOG.md](CHANGELOG.md): 버전별 변화

## 라이선스

라이선스는 아직 정하지 않았다. 배포본에 들어가는 글꼴은 각 제작자의 조건을 따르며, 글꼴 파일을 따로 팔거나 묶음을 남에게 넘기지 않는다. FFmpeg의 조건은 배포본의 `FFMPEG-LICENSE.txt`에 있다.
