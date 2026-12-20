# one

Windows 11용 긴 녹화 영상 편집기. 멀티트랙 컷 편집, 자동 자막, 오디오 보정, 색보정을 지원한다.

![one 편집 화면](assets/preview.png)

[릴리스](https://github.com/hyunjun3952/one/releases)에서 `one-x.y.z-setup.exe`를 받아 실행한다(관리자 권한 없이 사용자 계정에 설치). 설치 없이 쓰려면 ZIP을 풀고 `one.exe`를 실행한다. 파일을 창에 끌어 놓고 `S`로 자른 뒤, 필요 없는 조각은 `Delete`로 지운다. 편집을 마치면 **내보내기**를 누른다. HEVC 내보내기에는 지원 GPU가 필요하다.

## 개발

Git Bash, Rust(MSVC), Visual Studio C++ Build Tools, LLVM을 설치한다.

```sh
sh scripts/dev.sh setup
cargo run --release -- clip.mkv
sh scripts/dev.sh check
```

[작업 규칙](AGENTS.md) · [변경 이력](CHANGELOG.md) · [라이선스](LICENSE)
