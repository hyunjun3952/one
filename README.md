<p align="center">
  <img src="assets/icon/one-256.png" width="128" alt="one의 아이콘">
</p>

<h1 align="center">one</h1>

<p align="center">긴 녹화를 유튜브 영상 한 편으로. Rust로 만든 빠른 편집기.</p>

<p align="center">
  <img src="docs/screenshot.png" alt="one의 편집 화면: 왼쪽 미디어, 가운데 미리보기, 오른쪽 속성, 아래 타임라인">
</p>

긴 녹화 영상을 잘라 자막을 달고 소리를 다듬어 내보내는 작업에 맞췄다. 디코딩과 인코딩은 그래픽카드가 맡고, 못 하면 프로세서가 한다. 원본 파일은 건드리지 않는다. 작업은 자동 저장되고 모든 편집은 실행 취소할 수 있다. 미리보기와 내보내기를 같은 코드로 그리므로 화면에서 본 그대로 나온다.

## 시작하기

Windows 11이 필요하다. 그래픽카드 인코더(NVIDIA, AMD, Intel)가 있으면 그것으로, 없으면 프로세서로 내보낸다. HEVC로 내보내려면 HEVC를 인코딩하는 그래픽카드가 있어야 한다.

`one-<버전>-windows.zip`을 풀고 `one.exe`를 실행한다. Windows가 실행을 막으면 "추가 정보" → "실행"을 누른다.

1. 녹화 파일을 창에 끌어다 놓는다.
2. `S`로 자르고, 필요 없는 조각은 골라서 `Delete`로 지운다.
3. "내보내기"를 누른다.

## 기능

| | |
|---|---|
| **컷 편집** | 다중 트랙, 트랙 잠금, 리플 삭제, 롤·슬립·슬라이드, 마커, 원본에서 구간 넣기, 멀티캠 |
| **자막과 제목** | SRT 가져오기와 내보내기, 음성 인식 자동 자막(whisper.cpp), 대본으로 편집, 하이라이트 추천, PC에 설치된 글꼴 사용 |
| **소리** | 믹서, 노이즈 제거, 덕킹, 무음 삭제, -14 LUFS 맞춤, 내레이션 녹음 |
| **효과와 색** | 전환, 키프레임, 속도 변경, 색보정과 LUT, 크로마키, 마스크, 손떨림 보정, 모자이크 따라가기, 사람 배경 제거 |

## 내보내기

| 형식 | 비고 |
|---|---|
| H.264 | 그래픽카드 인코더(NVIDIA, AMD, Intel, Windows). 없으면 프로세서(OpenH264) |
| HEVC | 그래픽카드 인코더만 쓴다 |
| ProRes | HQ·LT·Proxy. Vulkan 인코더를 쓸 수 없으면 프로세서로 인코딩한다. Resizable BAR가 꺼진 PC에서는 브라우저 같은 프로그램이 GPU 메모리(BAR)를 다 쓰면 Vulkan 인코더가 시작하지 못할 수 있다 |
| WebM, GIF, MP3, WAV 등 | |

## 성능

i5-8500, RAM 16GB, RTX 3060 기준.

| 항목 | 결과 |
|---|---|
| 빈 프로젝트의 메모리 | 190MB |
| 1080p60 재생 | 컷을 넘어도 프레임 드롭 0 |
| 타임라인 탐색 (프록시) | 중앙값 8ms |
| 프록시 없이 스크럽할 때 첫 그림 (1080p / 4K HEVC, 키프레임 간격 250) | 중앙값 9ms / 16ms |
| 프록시 없이 정확한 프레임으로 탐색 (1080p / 4K HEVC) | 중앙값 82ms / 144ms |
| 클립 10만 개 프로젝트: 재생 위치의 그림 찾기 | 1µs 미만 |
| 클립 10만 개 프로젝트: 실행 취소 100단계 보존 시 최대 메모리 | 92MB |
| 클립 1만 개 프로젝트: 클립 가장자리 드래그 | 프레임당 3.6ms |
| 1080p60 H.264 내보내기 | 실시간의 3.6배 |
| 4K 원본을 1080p로 내보내기 | 실시간의 2.1배 |
| 1080p60 ProRes 내보내기 | 실시간의 1.5배 |

## 빌드

Windows 11에서 빌드한다. 먼저 [Git](https://git-scm.com/)(스크립트용 `sh`가 함께 온다), [Rust](https://rustup.rs/)(MSVC), Visual Studio Build Tools의 "C++를 사용한 데스크톱 개발", [LLVM](https://releases.llvm.org/)을 설치한다. 그다음 아래의 `setup`을 한 번 실행하면 Git hook과 FFmpeg 9.1이 준비되고 `PATH`가 잡힌다. 설정이 끝나면 터미널을 새로 열고 앱을 실행한다.

```powershell
sh scripts/dev.sh setup
cargo run --release -- clip.mkv          # 앱을 열고 파일을 가져온다
sh scripts/dev.sh check                  # format, clippy, 테스트
sh scripts/dev.sh package                # dist/one-<버전>-windows.zip
```

## 라이선스

[MIT](LICENSE). 프로그램에 들어 있는 글꼴 Pretendard는 SIL Open Font License를 따른다(배포본의 `PRETENDARD-LICENSE.txt`). FFmpeg의 조건은 배포본의 `FFMPEG-LICENSE.txt`에 있다.
