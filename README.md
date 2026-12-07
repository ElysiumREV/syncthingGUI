# Syncthing GUI

Interface gráfica leve e multiplataforma (Linux/Wayland e Windows) para o [Syncthing](https://syncthing.net/), feita em **Rust** + **Slint** (`renderer-software`).

## Funcionalidades (v0.1.0)

- Auto-detecção de URL, TLS e `API Key` a partir do `config.xml` do Syncthing.
- Monitoramento de pastas com status, progresso de sincronização, contagem de arquivos e ações rápidas (*Abrir*, *Escanear*, *Pausar/Retomar*).
- Monitoramento de dispositivos conectados, tráfego total e *Pausar/Retomar*.
- Taxas de download/upload em tempo real e atalho para a Web UI.
- Controle do serviço de usuário no Linux (`systemd --user` / `syncthing.service`): iniciar quando estiver offline, reiniciar, parar e habilitar/desabilitar inicialização automática com o usuário.
- Opção ao fechar a janela: manter o Syncthing rodando em segundo plano ou fechar e desligar o serviço também (com escolha configurável).

## Compilar e executar

```bash
cargo build --release
./target/release/syncthing-gui
```

Para rodar os testes unitários:

```bash
cargo test
```
