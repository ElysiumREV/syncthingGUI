# Syncthing GUI

Interface gráfica leve e multiplataforma (**Linux/Wayland** e **Windows**) para o [Syncthing](https://syncthing.net/), feita em **Rust** + **Slint** (`renderer-software`, sem GTK/Qt/GPU).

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
- Integração desktop completa: ícone na bandeja (**System Tray / Waybar** via `StatusNotifierItem` no Linux e bandeja nativa no Windows) com cor dinâmica por status, opção de **minimizar para a bandeja**, flag `--minimized`, notificações desktop, ícone embutido no `.exe` do Windows e atalho `.desktop` no Linux.

## Instalação

### Arch Linux / CachyOS (`PKGBUILD`)

```bash
cd packaging/arch
makepkg -si
```

Isso instala o binário em `/usr/bin/syncthing-gui`, o ícone SVG e o atalho `.desktop` no sistema.

No **Hyprland** (`~/.config/hypr/hyprland.lua`), você pode iniciar direto na bandeja com:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("syncthing-gui --minimized")
end)
```

### Windows

Baixe o arquivo `syncthing-gui-*-windows-x86_64.zip` na página de [Releases](https://github.com/ElysiumREV/syncthingGUI/releases), extraia e execute `syncthing-gui.exe` (executável único, sem DLLs extras e com ícone embutido).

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
