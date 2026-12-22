#!/usr/bin/env bash
# Gate único do storage-auy. stdout = dados; stderr = logs. Uso: ./tools/verify.sh [--json] [--strict]
set -uo pipefail
cd "$(dirname "$0")/.."

json=0
strict=0
for arg in "$@"; do
  case "$arg" in
    --json) json=1 ;;
    --strict) strict=1 ;;
    --help|-h) echo 'uso: ./tools/verify.sh [--json] [--strict]'; exit 0 ;;
    *) echo "flag desconhecida: $arg" >&2; exit 2 ;;
  esac
done

declare -a gates=() states=() details=()
add() { gates+=("$1"); states+=("$2"); details+=("${3:-}"); }
run_gate() {
  local name=$1
  shift
  printf '[%s] %s\n' "$name" "$*" >&2
  if "$@" >&2; then add "$name" pass ''; else add "$name" fail ''; fi
}
not_run() { add "$1" not_run "$2"; }

run_gate fmt.check cargo fmt --all --check
run_gate size.file_length bash tools/check_file_length.sh .
run_gate manifest.boundaries python3 tools/gen_boundaries.py --check
run_gate lint.clippy.all cargo clippy --all-targets --all-features --locked -- -D warnings
run_gate lint.clippy.min cargo clippy --all-targets --no-default-features --locked -- -D warnings
run_gate doc.build.all env RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --all-features --locked
run_gate doc.build.min env RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --no-default-features --locked
run_gate test.all cargo test --all-features --locked
run_gate test.min cargo test --no-default-features --locked
run_gate test.ui.all cargo test --all-features --locked --test ui
run_gate test.ui.min cargo test --no-default-features --locked --test ui
run_gate test.ui_digest.all cargo test --all-features --locked --test ui_digest
run_gate obs.instrument.self_test bash tools/check_instrumentation.sh --self-test
run_gate obs.instrument.coverage bash tools/check_instrumentation.sh
run_gate obs.capture cargo test --locked --all-features --test observability --test telemetry_timing \
  --test telemetry_zero_cost --test telemetry_redaction --test telemetry_boundary

# Matriz de 16 features por loop explícito (não depende de cargo-hack):
for feature in memory links disk s3 digest digest-image digest-audio digest-ai-transcribe \
  digest-pdf digest-sheets digest-video digest-docs digest-zip digest-code \
  digest-password-export encrypt-at-rest; do
  run_gate "feature.$feature" cargo check --locked --no-default-features --features "$feature"
done
run_gate feature.isolation bash -c '! cargo tree --locked --no-default-features --features digest -e normal | grep -Eq " (calamine|zip|html-auy|aws-sdk-s3) v"'

if command -v cargo-deny >/dev/null 2>&1; then run_gate deps.policy cargo deny check; else not_run deps.policy 'cargo-deny ausente'; fi
if command -v cargo-machete >/dev/null 2>&1; then run_gate deps.unused cargo machete; else not_run deps.unused 'cargo-machete ausente'; fi
if command -v typos >/dev/null 2>&1; then run_gate doc.typos typos; else not_run doc.typos 'typos ausente'; fi

pkg_args=()
if [ "${STORAGE_VERIFY_ALLOW_DIRTY:-0}" = 1 ]; then pkg_args+=(--allow-dirty); fi
run_gate pkg.list cargo package --list --locked "${pkg_args[@]}"
# `min-publish-age` (7 dias) é política do registry; o dry-run local valida o pacote,
# não a idade do `html-auy 0.4.0` recém-publicado. O release continua sujeito à janela.
run_gate pkg.dry_run env CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo publish --dry-run --locked "${pkg_args[@]}"

not_run evidence.s3_rustfs 'serviço RustFS não disponível neste ambiente; evidência em docs/evidence/s3-rustfs.md'
not_run api.public 'cargo-public-api ausente; relatório manual em docs/ref'
not_run api.semver 'cargo-semver-checks ausente; sem baseline publicado'
not_run maia.verify 'CLI MAIA repo/auy ausente neste ambiente'
not_run evidence.stage5.external 'validador PDF/UA real (verapdf), provedor de transcrição real e revisão manual de navegador/AT não executados neste ambiente; evidências por fatia em docs/evidence'

failed=0
not_run_count=0
passed=0
for state in "${states[@]}"; do
  case "$state" in
    pass) passed=$((passed + 1)) ;;
    fail) failed=$((failed + 1)) ;;
    *) not_run_count=$((not_run_count + 1)) ;;
  esac
done
success=true
[ "$failed" -eq 0 ] || success=false
if [ "$strict" -eq 1 ] && [ "$not_run_count" -gt 0 ]; then success=false; fi

if [ "$json" -eq 1 ]; then
  printf '{"success":%s,"command":"./tools/verify.sh","data":{"gates":[' "$success"
  first=1
  for i in "${!gates[@]}"; do
    [ "$first" -eq 1 ] || printf ','
    first=0
    printf '{"id":"%s","status":"%s","detail":"%s"}' "${gates[$i]}" "${states[$i]}" "${details[$i]//\"/\\\"}"
  done
  printf '],"failures":%d,"not_run":%d}}\n' "$failed" "$not_run_count"
else
  for i in "${!gates[@]}"; do
    printf '%-28s %s' "${gates[$i]}" "${states[$i]}"
    [ -n "${details[$i]}" ] && printf ' (%s)' "${details[$i]}"
    printf '\n'
  done
  printf 'verify: %s (%d gates, %d pass, %d fail, %d not_run)\n' "$success" "${#gates[@]}" "$passed" "$failed" "$not_run_count"
fi
[ "$success" = true ]
