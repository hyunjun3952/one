# TODO.md

세션이 지워져도 이어서 작업할 수 있도록 Claude가 기록하는 작업 메모. 작업을 시작할 때 읽고, 끝낼 때(커밋 전) 갱신한다. 끝난 작업의 자세한 내용은 git 기록과 `CHANGELOG.md`에 있다.

## 방금 한 일

- [x] 2026-12-20: CI가 두 번 연속 실패한 것을 고침. 스크럽·포기 테스트 2개(`a_scrubbed_picture_...`, `a_still_picture_being_made_...`)가 시험 영상을 `h264_nvenc`로 만들어 GPU 없는 러너에서 실패했다. 이 둘은 `cpu_pattern`(libx264 ultrafast, 키프레임 250마다, B프레임 없음)으로 만든다. 타이밍 검사는 녹화기 영상을 흉내 내므로 NVENC 그대로. `CUDA_VISIBLE_DEVICES=-1`로 5번 통과.

## 남은 할일

- [ ] AMD·Intel 그래픽카드 PC에서 실제로 내보내 보기(AMF, QSV 경로). 긴 H.264·HEVC 내보내기와 프록시 생성. 이 PC에서는 시작하지 않아 시험할 수 없다. MF 경로는 GPU 없는 GitHub 러너에서 확인됨(`encoder_for(H264)`가 `h264_mf`). NVENC를 가정하는 두 테스트는 `dev.sh ci`에서 뺐다.
- [ ] whisper 설치(`setup.rs`)는 CUDA 빌드를 받는다. NVIDIA가 없는 별도 Windows PC에서 앱 설치 UI부터 이어서 확인한다(CPU판은 GPU를 끈 상태로 실제 음성을 SRT로 만들어 봄).
- [ ] 남은 `unsafe`는 FFmpeg에 안전한 래퍼가 없는 것들이다: 하드웨어 장치(CUDA, Vulkan), swscale, `av_frame_make_writable`, 컨테이너 `start_time`, `av_guess_sample_aspect_ratio`, 스트림의 width/height와 extradata, `hw_device_ctx`. 안전한 래퍼가 ffmpeg-next에 생기면 바꾼다.
- [ ] (보류) 10만 클립 드래그를 16ms 안으로(지금 45ms, 1만 클립 3.6ms): 트랙의 클립을 덩어리(예: 512개)별 `Arc`로 나눈 쓸 때 복사 벡터를 직접 만든다. `track.clips`를 슬라이스로 쓰는 곳이 72개 파일 369군데라 큰 변경이다. 3시간 영상을 2초마다 잘라도 5천여 클립이라 지금은 하지 않음.

### 실제 장치·영상으로 확인할 것 (기능별 완성도 점검)

- [ ] **모자이크·블러 추적.** 실제 가려짐과 비슷한 물체가 교차하는 영상에서 오탐과 누락을 확인한다.
- [ ] **하이라이트·챕터 추천.** 실제 녹화에서 후보 재생 후 길이·제목을 조정하는 흐름을 검토한다.
- [ ] **무음 삭제·내레이션.** 중첩 시퀀스를 포함한 실제 작업과 USB 마이크·헤드셋을 동시에 연결한 환경을 시험한다.
- [ ] **손떨림 보정·사람 배경 제거.** 회전 흔들림, 패닝, 수동 키프레임이 있는 영상에서 비교한다. 배경 제거(이 PC에서 1080p 약 0.98초/프레임)는 머리카락, 빠른 움직임, 가려짐, VFR과 긴 클립 처리 시간·저장 용량 검증이 남았다.
- [ ] **긴 프로젝트의 기본 작업.** 실제 장시간 녹화에서 반복 조작, 폴더 정리, 버전 복구를 시험한다.
- [ ] **GUI 7단계 사용자 직접 시험.** 워크스루(T1~T6)와 같은 작업으로 전후 비교하고, 에이전트 예측(`ui-review/a.md`)과 실제 불편을 대조한다. 결과에 따라 아래 "하지 않기로 한 것"의 GUI 항목을 다시 판정한다.

## 다음 할일

### 테스트·CI/CD·유지보수 개선 (2026-12-20)

**1순위 — CI 누락과 배포 오류 방지**

- [ ] `scripts/dev.sh check`·`ci`·`.husky/pre-push`의 테스트 목록과 소요 시간을 비교한다. CPU 통합 테스트는 새 파일을 추가해도 CI에서 기본 실행되도록 하고, GPU·오디오·타이밍 검사는 별도로 분류한다. 이름 기반 `--skip`을 줄이고 필요하면 `cargo-nextest`로 격리와 동시 실행 제한을 시험한다.
- [ ] GPU 메모리 부족 등으로 생략한 검사와 재시도 후 통과한 검사를 결과 요약에 구분해 남긴다. GPU 검증 결과에 실제 검사한 커밋 SHA를 기록하고 릴리스 대상과 대조한다.
- [ ] `release.yml`에서 게시 전에 ZIP을 임시 폴더에 풀고 개발용 FFmpeg 경로 없이 패키지의 `one.exe`가 DLL을 로드하고 정상 종료하는지 확인한다. 필요한 경우 GPU 없이 실행 가능한 `--smoke-test`를 추가한다.
- [ ] `rust-toolchain.toml`로 로컬과 CI의 Rust 버전을 맞추고 CI·배포 빌드에 `--locked`를 적용한다. 도구 버전 갱신 절차도 기록한다.

**2순위 — 편집 데이터와 결과물 보호**

- [ ] 지원하는 이전 버전에서 저장한 프로젝트 샘플을 보관하고 최신 버전에서 열기 → 편집 → 다른 파일로 저장 → 다시 열기 후 트랙·클립·효과가 유지되는지 검증한다.
- [ ] 기존 fuzz 테스트의 범위를 확인하고 임의 편집 후 전체 실행 취소, 클립 분할 전후 길이 보존, 저장·로드 후 동등성을 검증한다. 실패한 작업 순서를 재현할 수 있게 남긴다.
- [ ] 기준 프로젝트의 렌더링 결과를 지정 시점별 기준 프레임과 비교한다. 코덱·GPU별 편차를 측정해 허용 오차를 정하고 실패 시 실제 프레임과 차이 이미지를 보관한다.

**3순위 — 성능 회귀와 유지보수 자동화**

- [ ] `dev.sh bench`와 `a_long_session_levels_off` 결과를 장비·드라이버·커밋 정보와 함께 JSON으로 저장한다. 같은 환경의 이전 결과와 탐색 지연(p50/p95/p99), 드롭 프레임, 내보내기 FPS, RAM·VRAM·핸들 추이를 비교해 Markdown 보고서를 만든다. 반복 측정으로 편차를 파악할 때까지 경고만 표시한다.
- [ ] 의존성·라이선스 검사(`cargo-deny`), 업데이트 알림(Dependabot), 미사용 의존성 점검을 도입한다. `cargo-llvm-cov`로 핵심 편집 로직의 테스트 공백을 정기적으로 확인한다.
- [ ] `docs/decisions/`에 프로젝트 파일 형식, GPU 디코딩, 미리보기 캐시 등 주요 설계의 선택 근거·단점·재검토 조건을 짧게 기록한다.
- [ ] 전용 Windows GPU 머신 확보 시 신뢰하는 커밋만 대상으로 야간 GPU·장시간 안정성 검사를 자동화한다. 릴리스 대상 커밋의 검증을 보장한 뒤 로컬 pre-push 부담을 줄인다.

## 하지 않기로 한 것

- 색 보정 표 조회 최적화: 조회를 빼고 재도 1080p 프레임당 5.4ms → 약 4.9ms. 시간은 메모리 대역폭에 든다.
- 트랙별 순차 커서, 프레임별 실행 계획 미리 계산, id 보조 인덱스: `layers`가 10만 클립에서 0.5µs, id로 찾기 0.47ms라 이득이 없다.
- 속도만 보고 nextest 들이기(6스레드 59~60초로 `cargo test`와 같았음), bench를 `timing` 프로필로(블렌드 내보내기 측정이 낮게 나옴). pre-push만 `RUST_TEST_THREADS=$(nproc)`.
- GUI(근거는 scratchpad `ui-review/verdict.md`, `verify-bundle2.md`. 세션이 지워지면 이 줄이 기록이다):
  - A6 속성 패널에서 소리 구역이 화면 구역 아래: 소리만 있는 클립은 바로 보이고 접힘이 기억된다.
  - A13 내보내기 창의 해상도는 글자뿐: 바꿀 일이 드물다.
  - A8 썸네일 창 미리보기 없음(비용 중), A14 자동 자막 진행률 없음(`whisper-cli` 출력을 읽어야 함), A16 960×600에서 패널이 좁음(드묾, 도구 줄 한 줄 고정은 줄바꿈 적응을 망가뜨림).
  - 클립 메뉴 아래쪽(원본 보기 등)이 스크롤 밑: 자동 편집이 먼저, 원본 보기는 카드로도 닿음. 960×600에서 도구 줄 두 줄(B19 줄바꿈).
  - Delete 키 배정(그냥 Delete가 당기기)은 관례 C3과 반대지만 사용자 결정으로 그대로 둔다.

## 참고 기록

- **Vulkan ProRes 초기화 실패**("Not enough space"): 이 PC는 Resizable BAR가 꺼져 있어 `DEVICE_LOCAL|HOST_VISIBLE` 힙이 214MiB뿐이고, Chrome이 시간이 지나며 다 차지한다. `prores_ks_vulkan`은 32KB 표를 꼭 그 힙에 만들어 실패한다. 우리 쪽 누수는 없음을 쟀다. 앱은 원인과 해결책을 상태 표시줄에 알리고(`export::gpu_start_failure`), 테스트는 `GpuShort`일 때 GPU 쪽만 건너뛴다. 근본 해결은 BIOS에서 Resizable BAR 켜기(사용자 결정). 측정 도구는 BAR를 채우는 ash 프로그램(scratchpad `barfill`).
- **egui 슬라이더**는 기본이 `SliderClamping::Always`라 그리는 순간 보이는 자릿수로 반올림해 `changed`를 낸다. 프로젝트 값에 묶는 슬라이더는 `Edits`로 둔다.
- **CI 캐시**: 빌드 방식을 바꾸면 `rust-cache` 키도 바꿔야 새 캐시가 저장된다(지금 `unoptimised`).
- **가끔 늦는 타이밍 테스트**: `playing_across_a_cut_keeps_up`은 release와 timing 모두에서 가끔 한 번씩 늦는다(hook이 한 번 더 돌린다).
- **측정 기준값**(i5-8500, RTX 3060, release):
  - 탐색: 1080p 정확한 프레임 82ms(키프레임부터 디코딩), glimpse 9/10ms, 4K HEVC glimpse 16/18ms, 빠른 스크럽 1080p 21ms·4K 24ms.
  - 10만 클립(`core --test scale`, `drawing_and_dragging_many_clips`, `mixing_many_clips`): layers 0.5µs, clip_at 0.18µs, 믹스 블록 중앙값 0.04ms, 타임라인 가만히 0.05ms, 드래그 45ms/프레임(1만 3.6ms), 복사·비교·기록 0.0ms, 실행 취소 100회 최대 메모리 92MB.
  - 오래 쓴 세션(`a_long_session_levels_off`, 4K 60라운드): RAM 1.37~1.41GB, 핸들 790~793, VRAM 797MB로 일정. 닫으면 RAM 463MB, VRAM 92MB. VRAM은 성능 카운터 `GPU Process Memory`(`nvidia-smi`는 Windows에서 프로세스별 값을 주지 않음).
- **GUI 다시 평가할 때**: 공용 지시서(평가서 R1~R10, 심각도, 관례 C1~C5, CTA 표, 워크스루 18단계)는 `ui-review/brief.md`. 스크린샷은 `--shot 파일 --open <장면>`(장면: select, export, export-prores, mixer, silence, versions, keys, thumbnail, scopes, source, subtitles, many, menu-<file|edit|clip|play|subtitle|view>, clipmenu, small).

## 규칙 메모

- 커밋 메시지 끝의 Claude 표기 줄은 `commit-msg` 훅이 지운다(사용자가 원하지 않음).
- 앱을 실행해 확인할 때는 항상 `ONE_DATA_DIR`을 지정한다.
- `CHANGELOG.md`의 과거 항목은 고치지 않는다.
