# Syncthing GUI

[![Release](https://img.shields.io/github/v/release/ElysiumREV/syncthingGUI?style=flat-square)](https://github.com/ElysiumREV/syncthingGUI/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/ElysiumREV/syncthingGUI/release.yml?branch=main&style=flat-square&label=CI%20Linux%2FWindows)](https://github.com/ElysiumREV/syncthingGUI/actions)
[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)

Interface gráfica nativa, ultraleve e multiplataforma (**Linux/Wayland** e **Windows**) para o [Syncthing](https://syncthing.net/), feita em **Rust** + **Slint** (`renderer-software`, ~14 MB, ~6 MB de heap, 0% CPU em idle, sem GTK/Qt/GPU/Electron).

## Funcionalidades

- **Paridade completa com a UI Web do Syncthing** sem precisar abrir o navegador (`127.0.0.1:8384`).
- Auto-detecção de URL, TLS e `API Key` a partir do `config.xml` do Syncthing.
- Assistente de Configuração Inicial (primeiro uso): verifica instalação do `syncthing`, gera `config.xml` e `API Key` automaticamente (`syncthing generate`), habilita/inicia o serviço, define o nome do dispositivo, copia o Device ID e ajuda a criar a primeira pasta e conectar o primeiro dispositivo.
- **Gestão completa de Pastas**: status, progresso, contagem de arquivos, ações rápidas (*Abrir*, *Detalhes*, *Escanear*, *Pausar/Retomar*, *Editar*), **Reverter alterações locais** (pastas *Somente receber*), **Sobrescrever alterações** (pastas *Somente enviar*), edição de **Padrões de exclusão (`.stignore`)** com presets de 1 clique, **Versionamento de arquivos** (*Nenhum*, *Lixeira*, *Simples*, *Escalonado*), **FS Watcher** e intervalo de reescaneamento.
- **Gestão completa de Dispositivos**: pareamento (`+ Adicionar Dispositivo`), modal **Meu ID & QR Code** nativo (para escanear no celular/Android sem navegador), pedidos pendentes (aceitar/recusar), progresso de conclusão por par (`%`), última atividade (*visto por último*), edição de endereços (`dynamic` ou `tcp://...`), compressão (*Metadados*/*Sempre*/*Nunca*), *Aceitar pastas automaticamente*, *Introdutor* e **Pausar/Retomar tudo**.
- **Diagnóstico por pasta (Detalhes)**: fila de arquivos pendentes, erros específicos por arquivo, última alteração e detector local de conflitos (`.sync-conflict-*`) com remoção segura.
- **Aba Atividade e Logs**: histórico de alterações recentes de sincronização (`/rest/events/disk`), logs do Syncthing em tempo real (`/rest/system/log`) e botão para limpar alertas/erros do daemon.
- **Opções globais de Rede e Serviço**: nome do dispositivo local, **Limite de Banda** (download/upload em KiB/s + aplicar na LAN), *Descoberta Global*, *Descoberta Local*, *Relays*, *NAT Traversal (UPnP)*, reinicialização via API (`/rest/system/restart`) e controle do `systemd --user` (`syncthing.service`) no Linux.
- **Instância única (*Single Instance*)**, `app_id` Wayland (`syncthing-gui`) e atalhos de teclado (`Esc`, `Ctrl+R`/`F5`, `Ctrl+1/2/3/4`).
- **Auto-atualização integrada (sem `sudo`)**: verifica novas releases no GitHub em segundo plano, exibe aviso discreto com botão **Atualizar agora**, valida o hash **SHA-256** (`SHA256SUMS.txt`), substitui o binário de forma atômica e reinicia o app automaticamente (no Linux em `~/.local/bin` e no Windows).
- Integração desktop completa: ícone na bandeja (**System Tray / Waybar** via `StatusNotifierItem` no Linux e bandeja nativa no Windows) com cor dinâmica por status, opção de **minimizar para a bandeja**, flag `--minimized`, notificações desktop, ícone embutido no `.exe` do Windows e instalação de usuário (`--install` / `--uninstall`) no Linux.

## Instalação

### Linux — Instalação rápida por usuário (sem `sudo`, recomendado)

Instale a última release estável com verificação SHA-256 em 1 comando:

```bash
curl -fsSL https://raw.githubusercontent.com/ElysiumREV/syncthingGUI/main/install.sh | sh
```

Ou baixe o `.tar.gz` manualmente na página de [Releases](https://github.com/ElysiumREV/syncthingGUI/releases), extraia e execute:

```bash
./syncthing-gui --install
```

Isso instala o binário em `~/.local/bin/syncthing-gui`, o ícone SVG e o atalho `.desktop` em `~/.local/share/` **sem precisar de `sudo`** e habilita a **auto-atualização em 1 clique** pelo próprio aplicativo. Para remover depois:

```bash
syncthing-gui --uninstall
```

No **Hyprland** (`~/.config/hypr/hyprland.lua`), você pode iniciar direto na bandeja com:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("syncthing-gui --minimized")
end)
```

### Arch Linux / CachyOS (`PKGBUILD` — instalação global opcional)

```bash
cd packaging/arch
makepkg -si
```

Isso instala o binário em `/usr/bin/syncthing-gui` gerenciado pelo `pacman` (nesse modo o app apenas notifica quando há nova release, sem sobrescrever `/usr/bin`).

### Windows *(experimental)*

Baixe o arquivo `syncthing-gui-*-windows-x86_64.zip` na página de [Releases](https://github.com/ElysiumREV/syncthingGUI/releases), extraia em uma pasta do seu usuário (ex.: `%LOCALAPPDATA%\Programs\SyncthingGUI`) e execute `syncthing-gui.exe` (executável único, sem DLLs extras, com ícone embutido e auto-atualização sem precisar de administrador).

> **Nota:** o binário Windows é compilado e testado automaticamente no CI a cada release, porém o uso diário em máquinas Windows ainda está em validação — feedback e issues são bem-vindos!

## Compilar manualmente

```bash
cargo build --release
./target/release/syncthing-gui
# Ou para iniciar direto minimizado na bandeja:
./target/release/syncthing-gui --minimized
```

Para rodar os testes unitários:

```bash
cargo test
```

## Licença

Distribuído sob a licença **GNU GPL v3 ou posterior** — veja [LICENSE](LICENSE).
