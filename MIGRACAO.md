# Plano de migração do protótipo original

## Já implementado nesta base Rust

- Aplicação nativa com loop principal e janela.
- Rasterizador 3D próprio, com projeção em perspectiva e teste de profundidade.
- Câmera orbital em terceira pessoa.
- Movimentação relativa à câmera, corrida e ataque.
- Personagem temporário montado por primitivas, HUD e cenário medieval procedural.
- Workflow para gerar um ZIP Windows x64 automaticamente.

## Ainda pendente para equivalência com o protótipo C++

1. Portar o parser de `catalog.txt`, `geo.bin` e `textures.bin`.
2. Recriar materiais e amostragem de texturas.
3. Portar esqueleto, matrizes inversas de bind e amostragem dos clips de animação.
4. Substituir o herói e os objetos procedurais pelos modelos originais.
5. Implementar novamente água, sombras, transparência/cutout, partículas e efeitos.
6. Validar desempenho e qualidade em Windows real.

A etapa atual é uma base Rust funcional e independente; ela não afirma ter concluído esses itens pendentes.
