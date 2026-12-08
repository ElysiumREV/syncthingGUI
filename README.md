# Syncthing GUI

Interface gráfica leve e multiplataforma (**Linux/Wayland** e **Windows**) para o [Syncthing](https://syncthing.net/), feita em **Rust** + **Slint** (`renderer-software`, sem GTK/Qt/GPU).

## Funcionalidades (v0.1.0-alpha.2)

- Auto-detecção de URL, TLS e `API Key` a partir do `config.xml` do Syncthing.
- Assistente de Configuração Inicial (primeiro uso): verifica instalação do `syncthing`, gera `config.xml` e `API Key` automaticamente (`syncthing generate`), habilita/inicia o serviço, define o nome do dispositivo, copia o Device ID e ajuda a criar a primeira pasta e conectar o primeiro dispositivo.
- Monitoramento de pastas com status, progresso de sincronização, contagem de arquivos e ações rápidas (*Abrir*, *Detalhes*, *Escanear*, *Pausar/Retomar*, *Editar*).
- Criação rápida de novas pastas (`+ Nova Pasta`) com seletor nativo de diretórios (`xdg-portal` no Linux / Explorer no Windows), pareamento de dispositivos remotos (`+ Adicionar Dispositivo`) e cópia do seu ID com 1 clique.
- Pedidos pendentes de conexão de dispositivos e compartilhamento de pastas (aceitar ou recusar direto no app).
- Edição e remoção de pastas e dispositivos, incluindo gerenciamento de quais dispositivos compartilham cada pasta.
- Diagnóstico por pasta (**Detalhes**): fila de arquivos pendentes, erros específicos por arquivo, última alteração e detector local de conflitos (`.sync-conflict-*`) com remoção segura.
- **Pausar tudo / Retomar tudo** em 1 clique (na aba Dispositivos e no menu da bandeja) e **Limite de Banda** (download/upload em KiB/s).
- **Instância única (*Single Instance*)**, `app_id` Wayland (`syncthing-gui`) e atalhos de teclado (`Esc`, `Ctrl+R`/`F5`, `Ctrl+1/2/3`).
- Controle do serviço de usuário no Linux (`systemd --user` / `syncthing.service`): iniciar quando estiver offline, reiniciar, parar e habilitar/desabilitar inicialização automática com o usuário.
- Integração desktop completa: ícone na bandeja (**System Tray / Waybar** via `StatusNotifierItem` no Linux e bandeja nativa no Windows) com cor dinâmica por status, opção de **minimizar para a bandeja**, flag `--minimized`, notificações desktop, ícone embutido no `.exe` do Windows e atalho `.desktop` no Linux.

## Instalação

### Arch Linux / CachyOS (`PKGBUILD`)

```bash
cd packaging/arch
makepkg -si
```

Isso instala o binário em `/usr/bin/syncthing-gui`, o ícone SVG e o atalho `.desktop` no sistema.

No **Hyprland**, você pode iniciar direto na bandeja adicionando ao `hyprland.conf`:

```ini
exec-once = syncthing-gui --minimized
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
