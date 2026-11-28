# JWLNX (Linux) — guia para agentes

App desktop nativo para Linux que reconstrói as funções centrais de um app Android de leitura
de Bíblia e publicações: Início (texto diário), Bíblia, Publicações (catálogo + downloads),
Mídia (vídeos/áudios), Reuniões (matéria da semana), Estudo pessoal (notas, etiquetas,
favoritos, backup `.jwlibrary` compatível com o celular), Pesquisa e Configurações.

## Stack
- Rust (edição 2024) + eframe/egui 0.37 (renderizador Glow; X11 e Wayland).
- rusqlite (SQLite embutido), ureq 3 (HTTPS), zip, flate2, chrono, serde_json, rfd (diálogos via portal XDG).
- Áudio e vídeo tocam dentro do app com a libvlc do sistema (`libvlc.so.5`, carregada com `libloading` só na hora de tocar; os quadros vêm por callbacks e viram textura). Sem VLC instalado, cai no reprodutor externo (vlc, totem, celluloid, mpv ou xdg-open).

## Comandos
- Compilar: `cargo build` (dentro desta pasta; Rust em `~/.cargo/bin`).
- Instalar para o usuário (sem sudo): `./install.sh` (compila em release e copia para `~/.local/bin`, com atalho em `~/.local/share/applications` e ícone em `assets/`); remover: `./uninstall.sh`.
- Testes: `cargo test`; testes que usam a internet ou a pasta `testdata/`: `cargo test -- --ignored`.
- Foto da tela (usada pela verificação automática): `./target/debug/jwlnx --screenshot shots/now.png`
  (desenha ~120 quadros, salva PNG e fecha; espera tarefas de rede até ~900 quadros).
- Abrir direto numa seção: `--section biblia|publicacoes|midia|video|audio|reunioes|estudo|pesquisa|configuracoes` (`video`/`audio` = abas da Biblioteca).
- Abrir um arquivo ao iniciar: `--open <arquivo.jwpub|.epub> [--doc N] [--follow N]` (`--follow` segue o N-ésimo link, para testes).
- Rolar o leitor até a foto N do texto (teste, com `--open … --doc`): variável `BIBLIOTECA_TESTE_FOTO=N`.
- Fotografar o catálogo no meio de um download (teste, com `--section publicacoes`): variável `BIBLIOTECA_TESTE_BAIXAR=N` (clica no N-ésimo cartão; com `BIBLIOTECA_TESTE_CANCELAR=1` clica de novo e cancela).
- Clicar no fone do leitor assim que ele aparece (teste, com `--screenshot`): variável `BIBLIOTECA_TESTE_OUVIR=1`.
- Apertar teclas no vídeo assim que ele tem duração (teste): variável `BIBLIOTECA_TESTE_TECLAS="cima,direita,esquerda,baixo"` (uma por quadro).
- Vídeos em sinais com referências (teste, com `BIBLIOTECA_TESTE_BAIXAR=N --section publicacoes`): `BIBLIOTECA_TESTE_FAIXA=N` toca a parte N; `BIBLIOTECA_TESTE_REFS=1` abre a lista da 1ª marcação com referências; `BIBLIOTECA_TESTE_REF=N` abre a N-ésima referência dela (depois de 4 s; `M,N` = da marcação M; também com `BIBLIOTECA_TESTE_REUNIAO=0 --section reunioes`); `BIBLIOTECA_TESTE_VOLTAR=1` aperta Voltar em seguida; `BIBLIOTECA_TESTE_ROLAR=N` rola o índice da publicação em sinais N pontos.
- Manter os controles do vídeo à mostra na foto da tela (teste): variável `BIBLIOTECA_TESTE_CONTROLES=1`.
- Abrir a imagem N ampliada (teste, com `--open <.jwpub> --doc`): variável `BIBLIOTECA_TESTE_AMPLIAR=N`.
- Selecionar um trecho e abrir as cores de marcação (teste): variável `BIBLIOTECA_TESTE_SELECAO="bloco,letra,bloco,letra"`.
- Abrir o editor de nota da unidade N no painel da direita (teste, com `--read`): variável `BIBLIOTECA_TESTE_NOTA=N`.
- Abrir a matéria da semana a partir de Reuniões (teste, com `--section reunioes`): variável `BIBLIOTECA_TESTE_REUNIAO=0` (apostila) ou `1` (A Sentinela).
- Usar outro idioma só naquela execução (teste, não grava): variável `BIBLIOTECA_TESTE_IDIOMA=LSB`; `BIBLIOTECA_TESTE_SO_SINAIS=1` abre o seletor de idioma filtrado nas línguas de sinais.
- Tocar uma mídia ao iniciar (teste): `--play <arquivo ou endereço>`.
- Abrir um capítulo da Bíblia: `--read <livro> <capítulo>` (ex.: `--read 43 3`).
- Usar uma pasta de dados de teste: `XDG_DATA_HOME=$PWD/testdata ./target/debug/jwlnx ...`.

## Estrutura
- `src/main.rs` — argumentos e janela.
- `src/app.rs` — estado, barra lateral, todas as seções, tarefas em segundo plano (threads + canal `Msg`).
- `src/reader.rs` — leitor (marcações por cor de trechos selecionados com o mouse, por palavra; notas, 10 favoritos numerados, índice, busca no texto).
- `src/doc.rs` — modelo de texto (blocos/trechos/unidades) e conversão de XHTML.
- `src/html.rs` — tokenizador HTML/XHTML tolerante. `src/rtf.rs` — leitor RTF (texto diário, reuniões).
- `src/inserts.rs` — tira do corpo do RTF os trechos inseridos (versículos, notas de rodapé, trechos de outras publicações) e os liga à referência para abrir no painel lateral.
- `src/bibleref.rs` — converte referências bíblicas por extenso do RTF ("Mateus capítulo 6 versículo 33") no formato impresso ("Mateus 6:33"), mantendo os links.
- `src/jwpub.rs` — .jwpub: índice, capa, fotos e legendas (colocadas no ponto original do texto por `place_images`); texto vindo da versão aberta (EPUB/RTF). O conteúdo protegido não é decifrado.
- `src/images.rs` — miniaturas do catálogo (baixadas em segundo plano, cache em `imagens/`).
- `src/booknames.rs` — nomes dos 66 livros em português, GERADOS do `mepsunit.db` (Bíblia em língua de sinais, que é só vídeo).
- `src/langs.rs` — tabela de idiomas GERADA a partir do `mepsunit.db` da versão Windows (não editar à mão); `EXTRA` traz o código ISO 639-3 e o idioma escrito associado de cada língua de sinais (o catálogo de publicações usa esse idioma escrito).
- `src/player.rs` — reprodutor interno (libvlc): barra de controles embaixo, o vídeo na área principal da própria janela (`video_view`) e o visualizador de imagens com o mesmo layout (`image_view`).
- `src/signrefs.rs` — referências dentro das marcações dos vídeos em língua de sinais: lê só o banco do `.jwpub` em sinais (HTTP Range) e liga marcação → parágrafo → trechos de outras publicações, fotos, vídeos, versículos e partes citadas.
- `src/refs.rs` — referências no texto (versículos, notas, outras publicações, vídeos) que abrem no painel lateral.
- `src/epub.rs` — EPUB (OPF, índice nav/ncx, navegação de livros/capítulos da Bíblia).
- `src/net.rs` — APIs públicas (pub-media, mediator, catálogo) e downloads.
- `src/catalog.rs` — consultas ao `catalog.db`. `src/userdata.rs` — `userData.db` (esquema 16) e backup.
- `src/meetings.rs` — regra de edição/semana das reuniões. `src/theme.rs` — cores, fontes do sistema.
- `MECHANICS.md` / `mechanics.json` — regras e números tirados do app original (fonte de verdade para o código).

## Dados
- Pasta de dados (mantém o nome antigo para não perder dados): `$XDG_DATA_HOME/biblioteca-linux` (padrão `~/.local/share/biblioteca-linux`):
  `settings.json`, `userData.db`, `catalog.db`, `publicacoes/<idioma>/...`, `publicacoes/index.json`, `midia/`.

## Referência visual
- O visual segue a versão Windows do original (barra roxa `#583183`, faixa de ícones, cabeçalho com abas, blocos da Bíblia por grupo). Valores e fontes em `MECHANICS.md`.

## Cuidados
- O texto protegido dentro do `.jwpub` (Document.Content) não é decifrado de propósito; o app mostra índice e fotos do `.jwpub` e busca o texto na versão aberta (EPUB/RTF).
- Mantenha o `userData.db` compatível com o esquema 16 do original (nomes de tabelas/colunas) para o backup funcionar no celular.
- Não copie logos, nomes de marca ou textos longos do original para o código; o conteúdo vem dos servidores em tempo de execução.
- Valores novos de regras vão primeiro para `MECHANICS.md` e `mechanics.json`, com a fonte ou `"estimated": true`.
- Não rode servidores ou observadores que não terminam.
