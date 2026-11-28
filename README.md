# Forja de Reinos — Rust nativo

Protótipo 3D nativo escrito em Rust, sem Unity, Unreal, Godot ou outra engine. O renderizador desta primeira etapa é um rasterizador 3D próprio em CPU; `minifb` é usado somente para criar a janela e ler teclado/mouse.

## Executar no Windows

O GitHub Actions compila automaticamente para Windows x64 a cada envio à branch `main`.

1. Abra a aba **Actions** deste repositório.
2. Entre no workflow **Build Windows x64** e abra a execução mais recente com status verde.
3. Na seção **Artifacts**, baixe `ForjaDeReinos-Windows-x64`.
4. Extraia o ZIP e execute `ForjaDeReinos.exe`.

O computador usado para jogar não precisa ter Rust, Cargo, Visual Studio ou uma engine instalada. O executável usa apenas APIs nativas do Windows e bibliotecas vinculadas na compilação.

## Controles

| Ação | Teclas / mouse |
|---|---|
| Movimentar | `W A S D` ou setas |
| Correr | `Shift` + movimento |
| Atacar | `J`, `Espaço` ou clique esquerdo |
| Girar câmera | `Q` / `E` ou arrastar com botão direito |
| Aproximar / afastar câmera | `=` / `-` |
| Sair | `Esc` |

## Estado desta migração

Esta é a **primeira base jogável em Rust**: janela nativa, loop de jogo, câmera em terceira pessoa, movimentação, corrida, ataque com espada, HUD de vida e cenário medieval procedural (praça, fonte rúnica, cristais, chalé, floresta, pedras e tochas).

O projeto C++ original fornecido na conversa contém um formato próprio de assets (`catalog.txt`, `geo.bin`, `textures.bin`) e dados de esqueleto/animação. A leitura desses pools, o skinning e a reprodução exata dos modelos, texturas e animações originais ainda não foram portados para Rust nesta primeira etapa. O personagem e os objetos desta base são geometria procedural temporária, não os modelos originais. Não confunda este primeiro build com a conversão completa do protótipo C++.

## Tecnologia

- Rust 2021
- `minifb` apenas para janela/entrada — não é uma engine de jogo
- Rasterização 3D própria em software
- Compilação Windows x64 feita pelo GitHub Actions
- Runtime sem assets externos nesta etapa

## Build local (opcional)

Para desenvolvimento, com Rust instalado:

```powershell
cargo run --release
```

Para quem só quer jogar, não é necessário instalar ferramentas: baixe o ZIP de **Artifacts** gerado pelo workflow.