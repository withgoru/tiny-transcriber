# 개발 규칙

macOS 회의 녹음·전사 앱. 범위와 설계는 [`docs/plan.md`](docs/plan.md)를 따른다. 규칙이나 설계를 바꿀 때는 해당 문서도 같은 PR에서 고친다.

## 스택

- Tauri 2, Rust(stable)
- SvelteKit(정적 빌드), TypeScript(strict), shadcn-svelte
- 패키지 관리: pnpm
- lockfile(`Cargo.lock`, `pnpm-lock.yaml`)은 커밋한다.

## 언어

- 문서와 PR 설명: 한국어
- 코드, 식별자, 주석, 커밋 메시지, 테스트 이름: 영어
- 화면 문구: 한국어

## TDD

모든 동작 변경은 테스트를 먼저 쓴다.

1. 실패하는 테스트를 쓰고, 예상한 이유로 실패하는지 확인한다.
2. 통과하는 최소한의 코드를 쓴다.
3. 테스트가 통과한 상태에서 정리한다.

- 버그 수정은 버그를 재현하는 테스트로 시작한다.
- 테스트를 건너뛰거나 지우거나 느슨하게 만들어 통과시키지 않는다.
- Rust는 `cargo test`, 프론트엔드는 Vitest와 Testing Library를 쓴다.

### 장치에 닿는 코드

마이크, 시스템 소리, 권한, 잠자기처럼 CI에서 돌릴 수 없는 코드는 다음과 같이 다룬다.

- OS 호출은 trait 뒤의 얇은 어댑터에만 둔다. 어댑터에는 판단 로직을 넣지 않는다.
- 시간축 정렬, 리샘플, 조각 저장, 복구, 전사 결과 병합은 가짜 구현으로 테스트한다.
- 어댑터는 Mac에서 직접 확인하고, 확인한 기기·macOS 버전·절차·결과를 PR에 적는다. 확인하지 못했으면 "미확인"이라고 적는다.

## 검사

코드가 있는 PR은 올리기 전에 모두 통과해야 하며, CI에서도 같은 명령을 돌린다.

```bash
pnpm build   # Tauri embeds the frontend, so build it before the Rust checks
pnpm models  # downloads the bundled models once
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
pnpm lint
pnpm check
pnpm test
```

경고를 끄는 설정(`#[allow]`, `eslint-disable` 등)에는 이유를 주석으로 남긴다.

## 이슈 먼저

- 모든 작업은 이슈에서 시작한다. 이슈 없이 브랜치를 만들거나 코드를 쓰지 않는다.
- 이슈에는 목표, 개발 방법, 먼저 쓸 테스트, 완료 기준, 선행 이슈를 적는다.
- 작업은 이슈에 적은 대로 한다. 방법이나 범위가 달라지면 구현하기 전에 이슈를 먼저 고친다.
- 작업 중 발견한 범위 밖의 일은 새 이슈로 만든다.
- PR 설명에 `Closes #번호`를 적는다. 첫 버전의 순서는 [v0.1 개발 계획](https://github.com/withgoru/tiny-transcriber/issues/17)을 따른다.

## GitHub Flow

- `main`은 항상 배포할 수 있는 상태로 둔다. `main`에 직접 커밋하거나 푸시하지 않는다.
- 작업 하나에 브랜치 하나, PR 하나. 최신 `main`에서 `feat/…`, `fix/…`, `chore/…`, `docs/…` 브랜치를 만든다 (도구가 브랜치를 지정하면 그것을 쓴다).
- PR 설명에는 무엇을 왜 바꿨는지, 어떻게 확인했는지, 확인하지 못한 것을 적는다.
- 병합은 squash만 쓰고, PR 제목이 `main`의 커밋 메시지가 된다. 병합한 브랜치는 지운다.

### 커밋 메시지

커밋과 PR 제목은 [Conventional Commits](https://www.conventionalcommits.org/)를 따른다.

```text
<type>(<scope>): <summary>
```

- type: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`
- scope(선택): `capture`, `transcription`, `storage`, `ui`, `release`
- summary는 영어 명령형, 소문자로 시작, 마침표 없음
- 호환이 깨지면 `!`를 붙이고 본문에 `BREAKING CHANGE:`를 적는다.

### 라벨

PR과 이슈에는 `type:` 라벨 하나를 붙이고, 해당하면 `area:` 라벨을 붙인다.

| 라벨 | 용도 |
|---|---|
| `type: feat` / `type: fix` / `type: docs` | `feat` / `fix` / `docs` |
| `type: refactor` | `refactor`, `perf` |
| `type: test` | `test` |
| `type: chore` | `chore`, `build`, `ci` |
| `area: capture` / `transcription` / `storage` / `ui` / `release` | 바뀌는 영역 |
| `needs: mac` | 실제 Mac에서 확인해야 함 |
| `status: blocked` | 다른 일을 기다리는 중 |

### 리뷰와 병합

- PR 리뷰와 병합은 advisor(작성하지 않은 별도의 Opus 에이전트)가 한다. 작성자는 자기 PR을 병합하지 않는다.
- advisor는 이슈의 완료 기준, diff, TDD 준수, 검사 결과, 문서 일치, 개인정보 규칙을 확인하고 결과를 PR 리뷰로 남긴다. 같은 GitHub 계정이라 approve는 할 수 없으므로 comment 리뷰에 판정(병합 가능 / 수정 필요)을 적는다.
- 수정이 필요하면 병합하지 않는다. 작성자가 고친 뒤 다시 리뷰받는다.
- CI가 있으면 통과해야 병합한다. CI를 만들기 전에는 문서 PR만 CI 없이 병합할 수 있다.

## 코드 원칙

- Rust의 앱 코드에서는 `unwrap`/`expect`로 사용자 데이터를 다루는 경로를 끝내지 않는다. 오류는 타입으로 돌려주고 화면에 알린다.
- `unsafe`는 OS 어댑터에만 두고, 안전한 이유를 `// SAFETY:` 주석으로 적는다.
- 오디오 콜백에서는 메모리 할당, 잠금 대기, 파일·로그 입출력을 하지 않는다.
- 녹음 경로의 실패가 가장 심각하다. 전사나 UI의 문제가 녹음을 멈추거나 저장된 오디오를 지워서는 안 된다.
- 의존성을 추가할 때는 PR에 이유와 라이선스를 적는다.

## 개인정보

- 앱은 오디오와 전사문을 네트워크로 보내지 않는다.
- 로그에 전사문, 고유명사 목록, 참석자 이름을 남기지 않는다.
- 실제 회의 녹음과 전사문은 저장소에 커밋하지 않는다. 테스트 음성은 배포가 허용된 것만 출처와 함께 둔다.

## 모델과 외부 코드

- tinyasr는 커밋을 고정해 쓴다.
- 모델 파일은 저장소에 커밋하지 않는다. 고정한 커밋에서 받아 SHA-256을 확인하는 스크립트로 준비한다.
