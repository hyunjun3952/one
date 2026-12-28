# one

Windows 11·Linux(x86_64)용 긴 녹화 영상 편집기. 멀티트랙 컷 편집, 자동 자막, 오디오 보정, 색보정을 지원한다.

![one 편집 화면](assets/preview.png)

[릴리스](https://github.com/hyunjun3952/one/releases)에서 `one-x.y.z-setup.exe`를 받아 실행한다(관리자 권한 없이 사용자 계정에 설치). 설치 없이 쓰려면 ZIP을 풀고 `one.exe`를 실행한다. Linux(x86_64)는 `one-x.y.z-linux.tar.gz`를 풀고 `one`을 실행한다.

설치본은 새 버전을 자동으로 받아 종료할 때 설치한다. 원하지 않으면 보기 메뉴의 "자동 업데이트"를 끈다.

## 주요 기능

- 멀티트랙 컷 편집, 중첩 시퀀스, 멀티캠
- 자동 자막, 무음·군말 삭제
- 오디오 보정, 내레이션 녹음
- 색보정, 손떨림 보정, 배경 제거
- HEVC 등으로 내보내기(HEVC는 지원 GPU 필요)

## 사용법

1. `Ctrl+I`를 누르거나 파일을 창에 끌어 놓아 가져온다.
2. 왼쪽 위 미디어 목록에서 파일을 타임라인으로 끈다.
3. `Ctrl+K`(또는 `S`)로 자르고 필요 없는 조각을 삭제한다.
4. `Ctrl+M`으로 내보낸다.

다른 PC로 옮길 때는 파일 메뉴의 "프로젝트 파일 모으기"를 쓴다. 옮긴 폴더에서 프로젝트를 열면 옆에 있는 같은 이름의 파일을 찾아 연결한다.

타임라인 왼쪽에서 마우스 도구를 고른다.

| 도구 | 키 |
| --- | --- |
| 선택 | `V` |
| 칼날 | `C` |
| 이동 | `H` |
| 확대(`Alt`+클릭은 축소) | `Z` |

| 동작 | 키 |
| --- | --- |
| 빈자리 남기고 삭제 | `Delete` |
| 삭제하고 당기기 | `Shift+Delete` |
| 잘라내기 / 복사 / 붙여넣기 | `Ctrl+X` / `Ctrl+C` / `Ctrl+V` |
| 원본 보기 | `Shift+V` |
| 명령 찾기 | `Ctrl+Shift+P` |

미디어는 `Ctrl`+클릭으로 여러 개 골라 `Delete`나 우클릭 메뉴로 제거한다. 전체 단축키는 `F1`로 본다. 단축키를 직접 바꾼 적이 있으면 단축키 창에서 초기화해야 새 기본 키가 적용된다.

## 개발

Windows는 Git Bash, Rust(MSVC), Visual Studio C++ Build Tools, LLVM, [pre-commit](https://pre-commit.com)을 설치한다. Linux는 Git, Rust, clang, pkg-config, ALSA 개발 패키지(Ubuntu는 `libasound2-dev`), pre-commit을 설치한다.

LLVM의 `libclang.dll`을 못 찾으면 `LIBCLANG_PATH`에 그 파일이 있는 폴더를 지정한다. 빌드하면 FFmpeg DLL이 `one.exe` 옆에 복사되어 PATH 설정 없이 실행된다.

```sh
sh scripts/dev.sh setup
cargo run --release -- clip.mkv
sh scripts/dev.sh check
```

[작업 규칙](AGENTS.md) · [변경 이력](CHANGELOG.md) · [라이선스](LICENSE)
