# 테스트·배포 규칙

Git Bash에서 `sh scripts/dev.sh <명령>`을 실행한다.

| 명령 | 용도 |
| --- | --- |
| `ci` / `check` | 기본 검사 / NVIDIA 검사 포함 |
| `gpu` / `audio` | GPU·타이밍 / 실제 마이크 검사 |
| `bench` | `target/one-benchmarks/`에 JSON과 비교 보고서 저장 |
| `package` | `dist/`에 Windows ZIP과 설치 파일(Inno Setup 필요), Linux에서는 tar.gz 생성 |

## 테스트

- CPU 통합 테스트는 `crates/*/tests/`에 둔다. GPU 전용은 `gpu-tests`로 구분한다. 타이밍은 `timing_`, 마이크 테스트는 `audio_`로 시작한다.
- `ONE_FUZZ_SEED`로 무작위 편집 실패를 재현한다. 렌더 비교 실패 시 기준·실제·차이 PPM을 보관한다.
- 벤치마크는 같은 장비와 도구 버전의 깨끗한 작업 트리 결과를 기준으로 비교한다. 장시간 테스트만 하려면 `powershell -File scripts/bench-report.ps1 -LongSessionOnly`를 실행한다.

## 배포

- 버전은 `Cargo.toml`과 `CHANGELOG.md`에 기록한다. `vX.Y.Z` 태그를 푸시하면 CI와 Windows ZIP·설치 파일과 Linux tar.gz 빌드·스모크 테스트를 동시에 돌리고, 모두 통과하면 게시한다.
- 배포 빌드는 의존성 캐시를 쓴다. 캐시는 main에서만 저장한다(`Cargo.lock`, 툴체인, 빌드 스크립트가 바뀌면 다시 만든다). 캐시가 의심되면 `release.yml`의 `shared-key`를 바꾼다.
- pre-push는 통과한 커밋을 `.git/one-verified`에 적고, 같은 커밋을 다시 푸시할 때(태그 등)는 검사하지 않는다.
- Rust는 `rust-toolchain.toml`, FFmpeg 빌드와 체크섬은 `scripts/dev.sh`, 검사 도구 버전은 `.github/workflows/maintenance.yml`에서 갱신한다. 갱신 후 `ci`, `check`, `package`와 ZIP 스모크 테스트를 실행한다.
- 전용 Windows GPU 러너의 라벨을 `ONE_GPU_RUNNER`에 지정하면 야간 검사와 릴리스 SHA 검증이 활성화된다. NVIDIA 드라이버와 오디오 출력 장치가 필요하다. 자체 호스팅 러너는 보호된 `main`의 `gpu.yml`만 실행하도록 제한한다. [러너 그룹 설정](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/manage-access)
