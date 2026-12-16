#!/usr/bin/env sh
# Instalador por usuário (sem sudo) do Syncthing GUI para Linux x86_64.
# Baixa a última release estável do GitHub, valida SHA-256 e instala em ~/.local/bin.
set -eu

REPO="ElysiumREV/syncthingGUI"

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        printf 'Erro: comando obrigatório "%s" não encontrado.\n' "$1" >&2
        exit 1
    fi
}

OS="$(uname -s)"
ARCH="$(uname -m)"

if [ "$OS" != "Linux" ]; then
    printf 'Erro: este instalador é apenas para Linux (detectado: %s).\n' "$OS" >&2
    exit 1
fi

if [ "$ARCH" != "x86_64" ]; then
    printf 'Erro: arquitetura "%s" não suportada por binários pré-compilados (apenas x86_64).\n' "$ARCH" >&2
    exit 1
fi

need_cmd curl
need_cmd tar
need_cmd sha256sum

if [ -n "${VERSION:-}" ]; then
    TAG="$VERSION"
else
    printf 'Consultando última release estável em github.com/%s...\n' "$REPO"
    API_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" \
        -H "User-Agent: syncthing-gui-installer" \
        "https://api.github.com/repos/${REPO}/releases/latest")"
    TAG="$(printf '%s\n' "$API_JSON" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -z "$TAG" ]; then
        printf 'Erro: não foi possível identificar a versão mais recente.\n' >&2
        exit 1
    fi
fi

STAGE="syncthing-gui-${TAG}-linux-x86_64"
ARCHIVE="${STAGE}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT INT TERM

printf 'Baixando %s...\n' "$ARCHIVE"
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMPDIR}/${ARCHIVE}"
curl -fsSL "${BASE_URL}/SHA256SUMS.txt" -o "${TMPDIR}/SHA256SUMS.txt"

printf 'Verificando integridade SHA-256...\n'
EXPECTED_LINE="$(grep "[[:space:]]${ARCHIVE}\$" "${TMPDIR}/SHA256SUMS.txt" || true)"
if [ -z "$EXPECTED_LINE" ]; then
    printf 'Erro: hash de %s não encontrado em SHA256SUMS.txt.\n' "$ARCHIVE" >&2
    exit 1
fi
(cd "$TMPDIR" && printf '%s\n' "$EXPECTED_LINE" | sha256sum -c - >/dev/null)

printf 'Extraindo e instalando em ~/.local/bin (sem sudo)...\n'
tar -xzf "${TMPDIR}/${ARCHIVE}" -C "$TMPDIR"
"${TMPDIR}/${STAGE}/syncthing-gui" --install

case ":${PATH}:" in
    *":${HOME}/.local/bin:"*) ;;
    *)
        printf '\nAviso: %s/.local/bin não está no seu PATH atual.\n' "$HOME"
        printf 'Adicione ao seu shell (ex.: ~/.bashrc ou ~/.zshrc):\n'
        printf '  export PATH="$HOME/.local/bin:$PATH"\n'
        ;;
esac

printf '\nPronto! Syncthing GUI %s instalado com auto-atualização ativa.\n' "$TAG"
