#!/usr/bin/env bash
# Cobertura estrutural de instrumentação do storage-auy (não prova comportamento).
set -uo pipefail

required_ops=(
  'storage.object_path.parse|public'
  'storage.object_path.validate|internal'
  'storage.media_type.try_new|public'
  'storage.metadata.validate|internal'
  'storage.limits.new|public'
  'storage.service.new|public'
  'storage.service.capabilities|public'
  'storage.put|public'
  'storage.get|public'
  'storage.head|public'
  'storage.delete|public'
  'storage.list|public'
  'storage.quarantine|public'
  'storage.promote|public'
  'storage.urls.new|public'
  'storage.urls.upload_url|public'
  'storage.urls.download_url|public'
  'storage.urls.verify_upload|public'
  'storage.urls.verify_download|public'
  'storage.urls.policy_validate|internal'
  'storage.crypto.seal|internal'
  'storage.crypto.open|internal'
  'storage.put.stream_limit|internal'
  'storage.put.stage|internal'
  'storage.promote.fence|internal'
  'storage.list.page|internal'
  'storage.get.stream|internal'
  'storage.disk.open|public'
  'storage.disk.put|internal'
  'storage.disk.get|internal'
  'storage.disk.head|internal'
  'storage.disk.delete|internal'
  'storage.disk.list|internal'
  'storage.disk.promote|internal'
  'storage.s3.connect|public'
  'storage.s3.put|internal'
  'storage.s3.get|internal'
  'storage.s3.head|internal'
  'storage.s3.delete|internal'
  'storage.s3.list|internal'
  'storage.s3.promote|internal'
  'storage.digest.plan|public'
  'storage.digest.execute|public'
  'storage.digest.promote_outputs|public'
  'storage.digest.sweep|public'
  'storage.digest.recipe|internal'
  'storage.encrypt_at_rest.new|public'
  'storage.encrypt_at_rest.put|internal'
  'storage.encrypt_at_rest.get|internal'
  'storage.encrypt_at_rest.head|internal'
  'storage.encrypt_at_rest.delete|internal'
  'storage.encrypt_at_rest.list|internal'
  'storage.encrypt_at_rest.promote|internal'
  'storage.encrypt_at_rest.reencrypt|public'
)

check_root() {
    local root=$1
    local fail=0
    local all
    all=$(find "$root/src" -type f -name '*.rs' -print0 | xargs -0 cat | tr '\n' ' ')
    if ! printf '%s' "$all" | grep -Eq 'auy_trace(_result)?![[:space:]]*\([[:space:]]*public[[:space:]]*,[[:space:]]*"storage"'; then
        printf 'check_instrumentation: FAIL — alvo público ausente\n' >&2
        fail=1
    fi
    if ! printf '%s' "$all" | grep -Eq 'auy_trace(_result)?![[:space:]]*\([[:space:]]*internal[[:space:]]*,[[:space:]]*"storage"'; then
        printf 'check_instrumentation: FAIL — alvo interno ausente\n' >&2
        fail=1
    fi
    local pair op target pattern
    for pair in "${required_ops[@]}"; do
        op=${pair%%|*}
        target=${pair##*|}
        pattern="auy_trace(_result)?![[:space:]]*\\([[:space:]]*${target}[[:space:]]*,[[:space:]]*\"storage\"[[:space:]]*,[[:space:]]*\"${op//./\\.}\""
        if ! printf '%s' "$all" | grep -Eq "$pattern"; then
            printf 'check_instrumentation: FAIL — operação ausente ou alvo incorreto: %s (%s)\n' "$op" "$target" >&2
            fail=1
        fi
    done
    if [ "$fail" -ne 0 ]; then
        printf >&2 '%s\n' \
            'correção: envolva a operação com auy_trace_result!(public|internal, "storage", "storage.<op>", { ... })' \
            'ou auy_trace!(public|internal, "storage", "storage.<op>", { ... }); o módulo é sempre "storage".'
        return 1
    fi
    return 0
}

self_test() {
    local tmp good bad
    tmp=$(mktemp -d) || return 1
    mkdir -p "$tmp/src" "$tmp/good/src" "$tmp/bad/src"
    {
        for pair in "${required_ops[@]}"; do
            op=${pair%%|*}
            target=${pair##*|}
            printf 'fn f() { auy_trace_result!(%s, "storage", "%s", { Ok::<(), ()>(()) }); }\n' "$target" "$op"
        done
    } > "$tmp/good/src/lib.rs"
    cp "$tmp/good/src/lib.rs" "$tmp/bad/src/lib.rs"
    sed -i '/storage\.s3\.promote/d' "$tmp/bad/src/lib.rs"
    good=0
    bad=0
    check_root "$tmp/good" >/dev/null 2>&1 && good=1
    check_root "$tmp/bad" >/dev/null 2>&1 || bad=1
    rm -rf "$tmp"
    if [ "$good" -eq 1 ] && [ "$bad" -eq 1 ]; then
        printf 'check_instrumentation: self-test ok\n'
        return 0
    fi
    printf 'check_instrumentation: self-test FAIL (good=%s bad=%s)\n' "$good" "$bad" >&2
    return 1
}

cd "$(dirname "$0")/.."
case "${1:-}" in
    --self-test) self_test ;;
    --self-test-only)
        self_test
        ;;
    '') check_root . ;;
    *)
        printf 'uso: tools/check_instrumentation.sh [--self-test]\n' >&2
        exit 2
        ;;
esac
