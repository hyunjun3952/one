# TODO.md

세션이 지워져도 이어서 작업할 수 있도록 Claude가 기록하는 작업 메모. 작업을 시작할 때 읽고, 끝낼 때(커밋 전) 갱신한다.

## 진행 중 / 방금 한 일

- [x] 2026-12-18: `DESIGN.md`를 `docs/DESIGN.md`로 이동(`git mv`). 참조를 `CLAUDE.md`, `README.md`, `crates/app/src/chrome.rs`, `crates/app/src/tests/startup.rs`에서 고침.
- [x] 2026-12-18: 프롬프트 감사(`/claude-api prompt-audit`). `CLAUDE.md`와 `TODO.md`는 바꿀 곳이 없었고, `.cargo/config.toml`의 낡은 주석(`scripts/fetch-ffmpeg.sh` → `scripts/dev.sh ffmpeg`)만 고침.
- 위 두 가지를 한 커밋으로 올림. `.rs`와 `.toml`이 바뀌어 훅이 코드 변경으로 보고 `dev.sh quick`(커밋), `dev.sh check`와 타이밍 검사(푸시)를 돌린다.

## 남은 할일

- [ ] (선택) `CHANGELOG.md` 과거 항목의 `DESIGN.md` 언급(235, 259, 310, 311행 근처)을 새 경로로 바꿀지 사용자에게 묻는다. 기본은 그대로 둔다.

## 다음 할일

- (아직 없음. 사용자가 새 작업을 주면 여기에 적는다.)

## 규칙 메모

- 커밋 메시지 끝의 Claude 표기 줄은 `commit-msg` 훅이 지운다(사용자가 원하지 않음).
- 앱을 실행해 확인할 때는 항상 `ONE_DATA_DIR`을 지정한다.
