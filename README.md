# Forja de Reinos — A Lenda da Fonte

Aventura 3D nativa em Rust, sem Unity, Unreal, Godot ou engine de jogos. O projeto usa `wgpu` diretamente para conversar com a GPU e `winit` para janela e eventos do sistema operacional. A cena, o personagem, as estruturas, as partículas e o HUD são gerados no próprio código; não há arquivos externos obrigatórios para abrir o jogo.

## Executar no Windows

A cada envio para `main`, o GitHub Actions valida o código e compila um pacote Windows x64.

1. Abra a aba **Actions** deste repositório.
2. Entre na execução mais recente de **Build Forja de Reinos** com status verde.
3. Em **Artifacts**, baixe `ForjaDeReinos-Windows-x64`.
4. Extraia o ZIP e execute `ForjaDeReinos.exe`.

O computador usado para jogar não precisa ter Rust, Cargo, Visual Studio ou uma engine instalada. O jogo requer um driver gráfico compatível com DirectX 12 ou Vulkan, normalmente fornecido pelo driver da placa de vídeo.

## Controles

| Ação | Controle |
|---|---|
| Movimentar | `W A S D` ou setas |
| Correr | `Shift` + movimento (consome fôlego) |
| Pular | `Espaço` |
| Golpe de espada | `J` ou clique esquerdo |
| Despertar uma runa próxima | `E` |
| Orbitar a câmera | Botão direito + arrastar |
| Ajustar a câmera | `Q` / `C` |
| Zoom | Roda do mouse |
| Sair | `Esc` |

## O que existe nesta versão

- Vale medieval estilizado com praça de pedra, fonte rúnica, lago, chalé, ruínas, penhascos e bosque.
- Árvores de copas verdes e outonais, pinheiros, flores, relva, pedras e tochas com chamas emissivas.
- Céu em gradiente, nuvens, neblina atmosférica, iluminação direcional e água animada.
- Herói em estilo chibi com túnica, botas, cachecol, espada e escudo; animação de caminhada, corrida, salto e golpe.
- Câmera orbital suave, zoom, colisões simples do personagem com estruturas e limites do vale.
- Objetivo de exploração: encontrar e despertar três runas; partículas e mensagem de conclusão.
- HUD de corações, fôlego, objetivo, progresso das runas e minimapa.

## Arquitetura

- `wgpu`: API gráfica de baixo nível. Não é engine de jogo.
- `winit`: janela e entrada nativas.
- `glam`: vetores, quaternions e matrizes.
- `bytemuck`: dados de vértices e uniformes enviados à GPU.
- `src/main.rs`: geometria, mundo, personagem, física simples, câmera, interface e renderização.
- `.github/workflows/windows-build.yml`: validação e compilação Windows x64 na nuvem.

## Build local (opcional)

Com Rust stable instalado para desenvolvimento:

```powershell
cargo fmt --all
cargo check --all-targets
cargo test --all-targets
cargo run --release
```

## Limites conhecidos

Esta revisão substitui o rasterizador CPU da primeira migração por renderização GPU e amplia bastante a cena e a jogabilidade. Ainda é uma aventura procedural independente: os modelos, texturas e clips de animação do pacote C++ original não foram convertidos para o novo formato Rust nesta revisão. Também não há áudio, salvamento, inimigos ou campanha longa. As colisões são aproximadas e o executável precisa ser testado em diferentes GPUs Windows para validar compatibilidade e desempenho fora do runner de CI.