# 작업 지침

작업 범위에 맞는 규칙을 확인한다.

- 편집·미디어는 [crates/AGENTS.md](crates/AGENTS.md)
- UI는 [crates/app/AGENTS.md](crates/app/AGENTS.md)
- 테스트·도구·배포는 [.github/AGENTS.md](.github/AGENTS.md)

앱 검증에는 임시 `ONE_DATA_DIR`을 쓴다. 사용자 변경은 `CHANGELOG.md`에 추가한다.

## 커밋 메시지

Conventional Commits 형식인 `<type>(<scope>): <description>`을 따른다. 범위가 분명하면 `<scope>`를 생략할 수 있다.
변경 성격에 맞춰 `feat`, `fix`, `docs`, `refactor`, `test`, `build`, `ci`, `chore` 등을 쓰고, 제목은 짧은 영어 명령형으로 적는다.
제목과 본문을 포함한 커밋 메시지 전체에서 영문은 소문자로 쓴다. 호환성을 깨는 변경은 제목의 `!`로 표시한다.
