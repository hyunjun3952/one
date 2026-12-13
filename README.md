# one

유튜브 롱폼 영상을 위한 영상 편집기. Rust로 만들었고 Windows 11과 NVIDIA 그래픽카드를 대상으로 한다.

![one의 편집 화면: 왼쪽 미디어, 가운데 미리보기, 오른쪽 속성, 아래 타임라인](docs/screenshot.png)

개발과 화면 확인은 Linux에서 했다. Windows용은 크로스 빌드까지만 확인했고 실행은 확인하지 않았다.

## 기능

- 컷 편집: 다중 트랙, 트랙 잠금, 리플 삭제, 롤·슬립·슬라이드, 마커, 원본에서 구간 넣기, 멀티캠, 바꿀 수 있는 단축키
- 자막과 제목: SRT 가져오기와 내보내기, 음성 인식 자동 자막(whisper.cpp), 대본으로 편집, 하이라이트 추천
- 소리: 믹서, 노이즈 제거, 덕킹, 무음 삭제, -14 LUFS 맞춤, 내레이션 녹음
- 효과와 색: 전환, 키프레임, 속도 변경, 색보정과 LUT, 크로마키, 마스크, 손떨림 보정, 모자이크 따라가기, 사람 배경 제거
- 내보내기: NVENC H.264·HEVC, ProRes, WebM, GIF, MP3, WAV 등

버전별 변화는 [CHANGELOG.md](CHANGELOG.md)에 있다.

## 요구 사항

- Windows 11
- NVIDIA 그래픽카드
- AVX2를 지원하는 CPU

## 사용하기

Windows 배포본(`one-<버전>-windows.zip`)을 전부 풀고 `one.exe`를 실행한다. 첫 사용법과 단축키는 배포본의 [READ-ME.txt](packaging/READ-ME.txt)에 있다.

작업은 `%APPDATA%\one`에 자동 저장된다. 원본 영상은 수정하지 않는다.

## 빌드

FFmpeg 9 개발 라이브러리가 필요하다.

```sh
scripts/fetch-fonts.sh                  # 글꼴을 fonts/에 받는다
cargo run --release -- clip.mkv         # 앱을 열고 파일을 가져온다
```

앱을 시험 삼아 실행할 때는 `ONE_DATA_DIR`를 지정한다. 지정하지 않으면 실제 작업 파일을 열고 자동 저장한다.

```sh
ONE_DATA_DIR=/tmp/one-test cargo run --release -- clip.mkv
```

변경을 올리기 전에 검사를 돌린다. `one-media` 테스트에는 `ffmpeg` 명령과 NVIDIA 그래픽카드가 필요하다.

```sh
git config core.hooksPath .husky        # 저장소를 받은 뒤 한 번
scripts/check.sh                        # format, clippy, 테스트
```

Linux에서 Windows 배포본을 만들려면 `mingw-w64-gcc`, `x86_64-pc-windows-gnu` 타깃, `ffmpeg-win/`에 푼 FFmpeg 9 win64 `lgpl-shared` 빌드가 필요하다.

```sh
scripts/package-windows.sh              # dist/one-<버전>-windows.zip
```

## 문서

- [PLAN.md](PLAN.md): 목표, 성능 목표, 단계
- [DESIGN.md](DESIGN.md): 화면 규칙
- [CLAUDE.md](CLAUDE.md): 코드 구조와 개발 규칙

## 라이선스

라이선스는 아직 정하지 않았다. 배포본에 들어가는 글꼴은 각 제작자의 조건을 따르며, 글꼴 파일을 따로 팔거나 묶음을 남에게 넘기지 않는다. FFmpeg의 조건은 배포본의 `FFMPEG-LICENSE.txt`에 있다.
