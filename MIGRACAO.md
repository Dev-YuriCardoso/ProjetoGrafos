# Revisão visual e técnica — Forja de Reinos

## Substituições principais

- Rasterizador 3D CPU/minifb removido.
- Renderização direta via `wgpu`, com depth buffer, buffers de vértices e shaders WGSL.
- Janela/entrada reescritas com `winit`.
- Câmera em terceira pessoa suavizada, com órbita de mouse e zoom.
- Cena recomposta com terreno em malha, praça de pedra, fonte, água animada, bosque, árvores outonais, pinheiros, flores, ruínas e chalé.
- Herói reconstruído com proporções chibi, túnica, cachecol, botas, espada e escudo; movimento, salto e golpe.
- HUD atualizado com vida, fôlego, objetivo, três runas, minimapa e dicas contextuais.
- Colisões simples, limite de mundo, interação com runas e efeitos de partículas.
- Workflow agora executa formatação, `cargo check`, testes e build Windows x64.

## Validações automáticas

O CI valida que a geometria gerada possui dados finitos, que o mundo possui uma quantidade razoável de vértices e que o estado inicial do jogo está consistente. Também compila para Windows x64 no GitHub Actions.

## Ainda não convertido do pacote C++ original

O formato proprietário `catalog.txt`, `geo.bin` e `textures.bin`, o skinning esquelético dos personagens e os clips originais continuam pendentes de portabilidade. Esta versão usa geometria procedural, em vez de fingir que os assets originais já estão no runtime Rust.

## Limitações/bugs conhecidos

- Sem áudio, salvamento, sistema de inventário, inimigos ou campanha longa.
- Colisores são aproximados por círculos e não substituem colisão contínua de malha.
- Sombras são principalmente iluminação/oclusão estilizada, não shadow maps completos.
- A validação de CI compila o binário Windows, mas não substitui teste manual em placas Intel, AMD e NVIDIA.