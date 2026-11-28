# JWLNX

App desktop nativo para **Linux** para ler a Bíblia e publicações, assistir vídeos e ouvir áudios, acompanhar as reuniões da semana e fazer estudo pessoal. É escrito em Rust com [egui](https://github.com/emilk/egui) e roda em X11 e Wayland.

É um projeto independente e não oficial. O conteúdo (textos, vídeos, imagens) vem dos servidores públicos em tempo de execução e não faz parte deste repositório.

## O que o app faz

- **Início**: texto diário, favoritos, Kit de Ensino e novidades.
- **Bíblia**: leitura por livro e capítulo, com marcação de trechos por cor, notas, favoritos numerados e busca.
- **Publicações**: catálogo (livros, brochuras, revistas…), com download em `.jwpub` por clique, abas de vídeo e áudio e leitura das publicações baixadas, com fotos e legendas no lugar certo.
- **Vídeo e áudio dentro da janela**: player próprio (libvlc) com controles, velocidade, tela cheia e visualizador de imagens.
- **Reuniões**: matéria da semana (apostila e revista de estudo) com fotos e ícones das seções; referências a outras publicações abrem no painel lateral.
- **Estudo pessoal**: notas (editor no painel da direita), etiquetas, favoritos e backup `.jwlibrary` compatível com o app do celular.
- **Línguas de sinais**: seletor de idioma com busca (inclui o código ISO), publicações com o mesmo catálogo do idioma escrito associado, índice com capas e durações, Bíblia em vídeo por capítulo, lista lateral de marcações, referências dentro de cada marcação (versículos, trechos de outras publicações, fotos e vídeos) e botão Voltar.
- **Atalhos nos vídeos com marcações**: ← / → marcação anterior ou próxima; ↑ / ↓ velocidade; espaço pausa; Esc sai da tela cheia.
- Tema claro/escuro e pesquisa.

## Instalação

### Requisitos

- Linux com X11 ou Wayland.
- [Rust](https://rustup.rs) (edição 2024, versão recente) e um compilador C (`build-essential`).
- **VLC** instalado (`libvlc.so.5`) para tocar vídeo e áudio dentro do app. Sem ele, o app abre a mídia no reprodutor do sistema.
  - Debian/Ubuntu/Zorin: `sudo apt install build-essential vlc`

### Instalar para o seu usuário (sem sudo)

```sh
git clone https://github.com/josiasjobs/biblioteca-linux.git
cd biblioteca-linux
./install.sh
```

O script compila em modo release e instala:

- o programa em `~/.local/bin/jwlnx` (garanta que `~/.local/bin` está no seu `PATH`);
- o atalho "JWLNX" no menu de aplicativos e o ícone.

Para remover: `./uninstall.sh` (seus dados são mantidos).

### Só compilar e rodar

```sh
cargo build --release
./target/release/jwlnx
```

## Uso

- Abrir direto numa seção: `jwlnx --section biblia|publicacoes|midia|video|audio|reunioes|estudo|pesquisa|configuracoes`
- Abrir um capítulo da Bíblia: `jwlnx --read 43 3`
- Abrir um arquivo: `jwlnx --open arquivo.jwpub` (ou `.epub`)
- Foto da tela: `jwlnx --screenshot saida.png`

## Dados

Tudo fica em `~/.local/share/biblioteca-linux` (ou em `$XDG_DATA_HOME/biblioteca-linux`): configurações, notas (`userData.db`), catálogo, publicações e mídias baixadas. O nome da pasta é o antigo, mantido para não perder dados.

## Desenvolvimento

```sh
cargo build     # compilar
cargo test      # testes
cargo test -- --ignored   # testes que usam a internet ou a pasta testdata/
```

Detalhes de estrutura, variáveis de teste e cuidados estão em [AGENTS.md](AGENTS.md). As regras e números tirados do app original, com a fonte de cada um, estão em [MECHANICS.md](MECHANICS.md) e `mechanics.json`.

## Observações

- O texto protegido dentro dos `.jwpub` não é decifrado; o app usa o índice e as imagens do arquivo e busca o texto na versão aberta.
- O banco `userData.db` segue o esquema do app original para o backup funcionar no celular.
