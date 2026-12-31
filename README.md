# tiny-transcriber

macOS 회의 녹음·전사 앱. 설계는 [`docs/plan.md`](docs/plan.md), 개발 규칙은 [`CLAUDE.md`](CLAUDE.md)를 봅니다.

## 개발

필요한 것: macOS 14.6 이상, Xcode Command Line Tools, Rust(stable), Node 22, pnpm 10.

```bash
pnpm install
```

```bash
pnpm models
```

```bash
pnpm tauri dev
```

검사 명령은 `CLAUDE.md`의 "검사"를 따릅니다.

## 고정 서명으로 `.app` 빌드

macOS는 마이크와 시스템 소리 권한을 앱의 bundle identifier와 서명에 묶어 둡니다. 권한을 시험할 때는 매번 같은 서명으로 빌드합니다.

1. 코드 서명 인증서를 준비합니다. Apple Development 인증서나, 키체인 접근 > 인증서 지원에서 만든 자체 서명 "Code Signing" 인증서를 씁니다.
2. 서명 ID를 확인합니다.

   ```bash
   security find-identity -v -p codesigning
   ```

3. 빌드합니다. 결과물은 `target/release/bundle/macos/`에 생깁니다.

   ```bash
   APPLE_SIGNING_IDENTITY="<서명 ID>" pnpm build:app
   ```

Developer ID 서명, 공증, 배포는 [#16](https://github.com/withgoru/tiny-transcriber/issues/16)에서 다룹니다.
