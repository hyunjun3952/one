# TODO.md

세션이 지워져도 이어서 작업할 수 있도록 Claude가 기록하는 작업 메모. 작업을 시작할 때 읽고, 끝낼 때(커밋 전) 갱신한다.

## 진행 중 / 방금 한 일

- [x] 2026-12-18: `DESIGN.md`를 `docs/DESIGN.md`로 이동, 프롬프트 감사(`.cargo/config.toml` 주석 수정). 커밋·푸시함.
- [x] 2026-12-18: `unsafe` 줄이기. `hdr.rs`는 전부 안전한 API로(프레임 태그 getter/setter, 색 평면은 따로 만들어 복사), `blend.rs`의 AVX2 런타임 분기는 빌드가 x86-64-v3라 중복이므로 삭제, `lib.rs`의 duration, rescale, 회전 행렬(`quarter_turns`), 디코더 timebase(`Demux::decoder`)도 안전하게. `hdr.rs`에는 출력 바이트를 고정하는 테스트를 먼저 추가함. `core`와 `app`은 `#![forbid(unsafe_code)]`, `media`는 `clippy::undocumented_unsafe_blocks`를 deny하고 남은 `unsafe`에 `// SAFETY:`를 달았다.
- [x] 2026-12-18: 1분 넘는 테스트 없애기. `one-media`를 dev 프로필에서 `opt-level = 2`로 빌드(motion 테스트 86초 → 18초). 벤치의 `slow_exports`를 내보내기마다 테스트 하나로 쪼갬(가장 긴 것 12초).

## 남은 할일

- [ ] 남은 `unsafe`는 FFmpeg에 안전한 래퍼가 없는 것들이다: 하드웨어 장치(CUDA, Vulkan), swscale, `av_frame_make_writable`, 컨테이너 `start_time`, `av_guess_sample_aspect_ratio`, 스트림의 width/height와 extradata, `hw_device_ctx`. 안전한 래퍼가 ffmpeg-next에 생기면 바꾼다.
- [ ] `bench.rs`의 `targets`가 47초로 1분에 가깝다. 늘어나면 쪼갠다.

## 다음 할일

- (아직 없음. 사용자가 새 작업을 주면 여기에 적는다.)

## 규칙 메모

- 커밋 메시지 끝의 Claude 표기 줄은 `commit-msg` 훅이 지운다(사용자가 원하지 않음).
- 앱을 실행해 확인할 때는 항상 `ONE_DATA_DIR`을 지정한다.
- `CHANGELOG.md`의 과거 항목은 고치지 않는다.
