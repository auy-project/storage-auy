#!/usr/bin/env bash
# Cobertura estrutural de instrumentação do storage-auy (não prova comportamento).
set -uo pipefail

required_ops=(
  'storage.crypto.open|internal'
  'storage.crypto.seal|internal'
  'storage.delete|public'
  'storage.digest.audio.descriptor|internal'
  'storage.digest.audio.encode|internal'
  'storage.digest.audio.execute|internal'
  'storage.digest.audio.plan|internal'
  'storage.digest.audio.probe|internal'
  'storage.digest.audio.recipe|public'
  'storage.digest.audio.transcribe|internal'
  'storage.digest.code.descriptor|internal'
  'storage.digest.code.execute|internal'
  'storage.digest.code.plan|internal'
  'storage.digest.config.new|public'
  'storage.digest.docs.descriptor|internal'
  'storage.digest.docs.execute|internal'
  'storage.digest.docs.load_html|internal'
  'storage.digest.docs.output|internal'
  'storage.digest.docs.plan|internal'
  'storage.digest.docs.sanitize_html|internal'
  'storage.digest.docs.to_markdown|internal'
  'storage.digest.docs.tool|internal'
  'storage.digest.docs.validate_recipe|internal'
  'storage.digest.docs.validate|internal'
  'storage.digest.execute|public'
  'storage.digest.image.descriptor|internal'
  'storage.digest.image.detect|internal'
  'storage.digest.image.encode|internal'
  'storage.digest.image.execute|internal'
  'storage.digest.image.plan|internal'
  'storage.digest.image.probe|internal'
  'storage.digest.image.recipe|public'
  'storage.digest.image.ssim|internal'
  'storage.digest.image.variant|internal'
  'storage.digest.limits.new|public'
  'storage.digest.media.hash|internal'
  'storage.digest.outputs.prepare|internal'
  'storage.digest.outputs.publish|internal'
  'storage.digest.password_export.descriptor|internal'
  'storage.digest.password_export.execute|internal'
  'storage.digest.password_export.new|public'
  'storage.digest.password_export.plan|internal'
  'storage.digest.password_export.recipe|public'
  'storage.digest.pdf.descriptor|internal'
  'storage.digest.pdf.execute|internal'
  'storage.digest.pdf.plan|internal'
  'storage.digest.pdf.validate|internal'
  'storage.digest.plan|public'
  'storage.digest.promote_outputs|public'
  'storage.digest.put_derivative|internal'
  'storage.digest.recipe|internal'
  'storage.digest.runner.hash_binary|internal'
  'storage.digest.runner.run|internal'
  'storage.digest.runner.sandbox|internal'
  'storage.digest.runner.validate_args|internal'
  'storage.digest.runner.verify_tool|internal'
  'storage.digest.runner.verify_version|internal'
  'storage.digest.runner.verify_wrapper|internal'
  'storage.digest.sandbox.new|public'
  'storage.digest.sheets.descriptor|internal'
  'storage.digest.sheets.execute|internal'
  'storage.digest.sheets.plan|internal'
  'storage.digest.source.read|internal'
  'storage.digest.source.verify|internal'
  'storage.digest.sweep|public'
  'storage.digest.tool.new|public'
  'storage.digest.tool.run|internal'
  'storage.digest.transcribe.parse|internal'
  'storage.digest.transcribe.render|internal'
  'storage.digest.transcribe|internal'
  'storage.digest.transcription.config|public'
  'storage.digest.transcription.validate|internal'
  'storage.digest.video.descriptor|internal'
  'storage.digest.video.encode|internal'
  'storage.digest.video.execute|internal'
  'storage.digest.video.plan|internal'
  'storage.digest.video.poster|internal'
  'storage.digest.video.probe|internal'
  'storage.digest.video.recipe|public'
  'storage.digest.video.subtitles|internal'
  'storage.digest.video.validate_probe|internal'
  'storage.digest.video.validate_recipe|internal'
  'storage.digest.worker.new|public'
  'storage.digest.workspace.create_input|internal'
  'storage.digest.workspace.create|internal'
  'storage.digest.workspace.read_input|internal'
  'storage.digest.workspace.read_output|internal'
  'storage.digest.workspace.sweep|internal'
  'storage.digest.workspace.write_output|internal'
  'storage.digest.zip.descriptor|internal'
  'storage.digest.zip.execute|internal'
  'storage.digest.zip.extract|internal'
  'storage.digest.zip.plan|internal'
  'storage.digest.zip.recipe|public'
  'storage.disk.container.encode_header|internal'
  'storage.disk.container.parse_prefix|internal'
  'storage.disk.container.parse_rest|internal'
  'storage.disk.delete|internal'
  'storage.disk.fs.lock|internal'
  'storage.disk.fs.open_inner|internal'
  'storage.disk.fs.open_temp|internal'
  'storage.disk.get|internal'
  'storage.disk.head|internal'
  'storage.disk.list_stream|internal'
  'storage.disk.list|internal'
  'storage.disk.object.header|internal'
  'storage.disk.object.head|internal'
  'storage.disk.object.open|internal'
  'storage.disk.object.precondition|internal'
  'storage.disk.open|public'
  'storage.disk.promote|internal'
  'storage.disk.put|internal'
  'storage.encrypt_at_rest.config.new|public'
  'storage.encrypt_at_rest.config.validate|internal'
  'storage.encrypt_at_rest.decrypt_chunk|internal'
  'storage.encrypt_at_rest.delete|internal'
  'storage.encrypt_at_rest.encrypt|internal'
  'storage.encrypt_at_rest.etag|internal'
  'storage.encrypt_at_rest.get|internal'
  'storage.encrypt_at_rest.head|internal'
  'storage.encrypt_at_rest.keyring.new|public'
  'storage.encrypt_at_rest.keyring.with_previous|public'
  'storage.encrypt_at_rest.list_decode|internal'
  'storage.encrypt_at_rest.list_stream|internal'
  'storage.encrypt_at_rest.list|internal'
  'storage.encrypt_at_rest.new|public'
  'storage.encrypt_at_rest.opaque_id|internal'
  'storage.encrypt_at_rest.open|internal'
  'storage.encrypt_at_rest.promote|internal'
  'storage.encrypt_at_rest.put|internal'
  'storage.encrypt_at_rest.reencrypt|public'
  'storage.encrypt_at_rest.stream_decrypt_all|internal'
  'storage.encrypt_at_rest.stream_decrypt_span|internal'
  'storage.etag.try_new|public'
  'storage.get.stream|internal'
  'storage.get|public'
  'storage.head|public'
  'storage.limits.new|public'
  'storage.limits.validate_list|internal'
  'storage.limits.validate_metadata|internal'
  'storage.limits.validate_path|internal'
  'storage.links.keyring.new|public'
  'storage.links.keyring.with_previous|public'
  'storage.list.page|internal'
  'storage.list|public'
  'storage.media_type.try_new|public'
  'storage.memory.delete|internal'
  'storage.memory.get|internal'
  'storage.memory.head|internal'
  'storage.memory.list|internal'
  'storage.memory.precondition|internal'
  'storage.memory.promote_locked|internal'
  'storage.memory.promote|internal'
  'storage.memory.put|internal'
  'storage.memory.read_body|internal'
  'storage.metadata.try_new|public'
  'storage.metadata.validate|internal'
  'storage.object_path.parse|public'
  'storage.object_path.validate|internal'
  'storage.promote.fence|internal'
  'storage.promote|public'
  'storage.public_base_url.parse|public'
  'storage.put.stage|internal'
  'storage.put.stream_limit|internal'
  'storage.put|public'
  'storage.quarantine|public'
  'storage.s3.connect|public'
  'storage.s3.credentials.try_new|public'
  'storage.s3.delete|internal'
  'storage.s3.etag|internal'
  'storage.s3.get|internal'
  'storage.s3.head|internal'
  'storage.s3.list_page|internal'
  'storage.s3.list_stream|internal'
  'storage.s3.list|internal'
  'storage.s3.map_put|internal'
  'storage.s3.promote|internal'
  'storage.s3.put|internal'
  'storage.s3.stream_upload|internal'
  'storage.service.capabilities|public'
  'storage.service.locate|internal'
  'storage.service.new|public'
  'storage.sha256.parse_hex|public'
  'storage.urls.download_url|public'
  'storage.urls.new|public'
  'storage.urls.policy_validate|internal'
  'storage.urls.upload_url|public'
  'storage.urls.verify_download|public'
  'storage.urls.verify_upload|public'
)

check_root() {
    local root=$1
    local fail=0
    local all
    all=$(find "$root/src" -type f -name '*.rs' -print0 | xargs -0 cat | tr '\n' ' ')
    if ! printf '%s' "$all" | grep -Eq '(auy_trace(_result)?|traced_(sync|async|value_sync))![[:space:]]*\([[:space:]]*public[[:space:]]*,[[:space:]]*"storage"'; then
        printf 'check_instrumentation: FAIL — alvo público ausente\n' >&2
        fail=1
    fi
    if ! printf '%s' "$all" | grep -Eq '(auy_trace(_result)?|traced_(sync|async|value_sync))![[:space:]]*\([[:space:]]*internal[[:space:]]*,[[:space:]]*"storage"'; then
        printf 'check_instrumentation: FAIL — alvo interno ausente\n' >&2
        fail=1
    fi
    local pair op target pattern
    for pair in "${required_ops[@]}"; do
        op=${pair%%|*}
        target=${pair##*|}
        pattern="(auy_trace(_result)?|traced_(sync|async|value_sync))![[:space:]]*\\([[:space:]]*${target}[[:space:]]*,[[:space:]]*\"storage\"[[:space:]]*,[[:space:]]*\"${op//./\\.}\""
        if ! printf '%s' "$all" | grep -Eq "$pattern"; then
            printf 'check_instrumentation: FAIL — operação ausente ou alvo incorreto: %s (%s)\n' "$op" "$target" >&2
            fail=1
        fi
    done
    if [ "$fail" -ne 0 ]; then
        printf >&2 '%s\n' \
            'correção: envolva a operação com auy_trace_result!(public|internal, "storage", "storage.<op>", { ... })' \
            'ou auy_trace!(...); para corpos com ?/return use traced_sync!/traced_async!/traced_value_sync!; o módulo é sempre "storage".'
        return 1
    fi
    return 0
}

self_test() {
    local tmp good bad
    tmp=$(mktemp -d) || return 1
    mkdir -p "$tmp/src" "$tmp/good/src" "$tmp/bad/src"
    {
        local index=0
        for pair in "${required_ops[@]}"; do
            op=${pair%%|*}
            target=${pair##*|}
            case $((index % 3)) in
                0) printf 'fn f() { auy_trace_result!(%s, "storage", "%s", { Ok::<(), ()>(()) }); }\n' "$target" "$op" ;;
                1) printf 'fn f() { traced_sync!(%s, "storage", "%s", { Ok::<(), ()>(()) }); }\n' "$target" "$op" ;;
                *) printf 'fn f() { traced_async!(%s, "storage", "%s", { Ok::<(), ()>(()) }); }\n' "$target" "$op" ;;
            esac
            index=$((index + 1))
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
