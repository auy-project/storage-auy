#!/usr/bin/env bash
# Gate `size.file_length` (docs/16): arquivo editável de texto <= 500 linhas.
#
# Migrado de knudge@d837b82 scripts/check_file_length.sh: raizes por argumento
# e varredura em qualquer diretorio sob elas, nao so em */src/*.
#
# Isencoes: arquivo com marcador de gerado nas 5 primeiras linhas, lockfiles
# (*.lock, inclusive Cargo.lock) e diretorios target/, .git/, _ref/, draft/.
# Extensoes editaveis de texto: .rs, .md, .sh, .toml, .yml, .yaml, .txt.
#
# Testes, exemplos, documentacao e configuracao contam: o limite e do arquivo,
# nao do codigo "de producao" dentro dele. Se o arquivo inflou, separe por
# responsabilidade em vez de estende-lo.
#
# Uso: templates/check_file_length.sh [raiz...]
set -euo pipefail

limit=500
status=0
roots=("$@")
if ((${#roots[@]} == 0)); then
    roots=(.)
fi

for root in "${roots[@]}"; do
    if [[ ! -d "$root" ]]; then
        printf 'ERRO: raiz inexistente: %s\n' "$root" >&2
        exit 1
    fi
done

while IFS= read -r -d '' file; do
    if head -n 5 "$file" | grep -q '@generated'; then
        continue
    fi
    lines=$(wc -l <"$file")
    if ((lines > limit)); then
        printf 'ERRO: %s tem %d linhas (limite %d). Separe por responsabilidade; se for gerado, marque @generated nas 5 primeiras linhas.\n' \
            "$file" "$lines" "$limit" >&2
        status=1
    fi
done < <(find "${roots[@]}" \
    -type d \( -name target -o -name .git -o -name _ref -o -name draft \) -prune -o \
    -type f ! -name '*.lock' \
        \( -name '*.rs' -o -name '*.md' -o -name '*.sh' -o -name '*.toml' \
           -o -name '*.yml' -o -name '*.yaml' -o -name '*.txt' \) -print0)

if ((status == 0)); then
    printf 'file-length: ok (limite %d)\n' "$limit"
fi
exit "$status"
