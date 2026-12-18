# TODO.md

세션이 지워져도 이어서 작업할 수 있도록 Claude가 기록하는 작업 메모. 작업을 시작할 때 읽고, 끝낼 때(커밋 전) 갱신한다.

## 진행 중 / 방금 한 일

- [x] 2026-12-18: 0.17.0 릴리스(버전 올림, 변경 기록 정리, 태그, 배포본 올림).
- [x] 2026-12-18: `DESIGN.md`를 `docs/DESIGN.md`로 이동, 프롬프트 감사, `unsafe` 줄이기(`core`, `app`은 forbid, `media`는 `// SAFETY:` 필수), 1분 넘는 테스트 없애기(`one-media`를 dev에서 `opt-level = 2`, 벤치 쪼개기). 커밋·푸시함.
- [x] 2026-12-18: 내보내기 병목을 쟀다(임시 타이머, 되돌림). VP9와 ProRes는 인코더가 시간 대부분을 쓰고(CPU 인코더), 색 보정 H.264는 합성 단계가 10ms/프레임으로 가장 길다. 그 안에서 보정이 5~6ms이고, 시험 영상이 노이즈라 표 조회가 캐시를 계속 놓치는 최악의 경우다. 더 짤 안전한 곳은 못 찾았다. 블렌드(CPU 합성)는 프레임당 6.5ms.
- [x] 2026-12-18: 탐색 최악값 178ms는 키프레임 간격(250프레임, 4초)에서 오는 설계상 한계다. 프록시를 쓰면 중앙값 8ms, 최악 13ms.
- [x] 2026-12-18: 퍼즈. 손상된 프로젝트 파일(잘라낸 것, 바이트를 바꾼 것)은 패닉 없이 거절되거나 열린다(`tests/damaged.rs`). 무작위 편집 연산 열(`random_edits_keep_every_invariant`)이 한도 밖 시간을 만드는 연산을 잡아서 고침: `TIMELINE_LIMIT`(= `i64::MAX / 8`)를 `lib.rs`에 두고 `move_group`, `slide`, `trim`(끝), `overlay`, `lay`(append, insert_range), `insert_range`, 제목, 마커, 분할, 속도 변경이 그 한도를 넘기지 않게 했다. 사람이 만들 수 없는 값이라 사용자에게 보이는 변화는 없다.
- [x] 2026-12-18: 벤치 `targets`를 `decoding`, `seeking`, `export_and_sound`로 쪼갬(가장 긴 것 37초, 소스 만드는 시간 포함).
- [x] 2026-12-18: GitHub 릴리스 v0.12.0~v0.16.0 삭제(태그는 남김). `README.md` 문장을 다듬고 겹치는 내용을 뺌.
- [x] 2026-12-18: 라이선스를 MIT로 정함(`LICENSE`, `Cargo.toml`, README, 배포본에 `LICENSE.txt`).
- [x] 2026-12-19: `README.md`의 "시작하기"를 필요한 내용만 남기고 줄임.
- [x] 2026-12-19: CI/CD 추가. `ci.yml`은 `dev.sh ci`(포맷, clippy, GPU 없이 도는 테스트)를, `release.yml`은 `v*` 태그에서 배포본과 GitHub 릴리스를 만든다. 로컬에서 `CUDA_VISIBLE_DEVICES=-1`로만 확인했고, GitHub 러너에서도 통과함: CI는 캐시 없이 39분, 캐시가 있으면 5분 30초. Release 수동 실행은 배포본(98MB)까지 만듦(`package` 단계 14분). 태그로 게시하는 단계만 다음 릴리스에서 처음 돈다.

- [x] 2026-12-19: `pre-push`를 빠르게 함. 타이밍 검사를 증분 프로필 `timing`으로 빌드하고(`core`를 고친 뒤 76초 → 20~30초), 빌드에 코어를 모두 쓴다. 처음 한 번은 `target/timing`(2.4GB)을 새로 만든다. `playing_across_a_cut_keeps_up`은 release와 timing 모두에서 가끔 한 번씩 늦는다(hook이 한 번 더 돌린다).

- [x] 2026-12-19: CI 컴파일 줄이기. `dev.sh ci`는 `cargo test` 한 번으로 돌고, 의존성 최적화와 디버그 정보를 끈다. `rust-cache` 키를 `unoptimised`로 바꿈(빌드 방식을 바꾸면 키도 바꿔야 새 캐시가 저장됨). 러너에서 캐시 없이 38분 44초 → 6분 38초. 새 방식의 캐시 있는 시간은 아직 안 잼.

## 남은 할일

- [ ] 다음 릴리스에서 태그 push로 GitHub 릴리스가 만들어지는지 본다.

- [ ] 남은 `unsafe`는 FFmpeg에 안전한 래퍼가 없는 것들이다: 하드웨어 장치(CUDA, Vulkan), swscale, `av_frame_make_writable`, 컨테이너 `start_time`, `av_guess_sample_aspect_ratio`, 스트림의 width/height와 extradata, `hw_device_ctx`. 안전한 래퍼가 ffmpeg-next에 생기면 바꾼다.
- 색 보정 표 조회 최적화는 하지 않기로 했다: 조회를 빼고 재도 1080p 프레임당 5.4ms에서 약 4.9ms로 1ms 줄 뿐이라, 시간은 표가 아니라 프레임 읽기·쓰기(메모리 대역폭)에 든다.

## 다음 할일

- (아직 없음. 사용자가 새 작업을 주면 여기에 적는다.)

## 규칙 메모

- 커밋 메시지 끝의 Claude 표기 줄은 `commit-msg` 훅이 지운다(사용자가 원하지 않음).
- 앱을 실행해 확인할 때는 항상 `ONE_DATA_DIR`을 지정한다.
- `CHANGELOG.md`의 과거 항목은 고치지 않는다.
