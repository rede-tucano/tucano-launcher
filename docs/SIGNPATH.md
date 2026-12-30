# Integração proposta com SignPath

Este documento é um rascunho. Não ativa nenhum workflow, não publica artefatos nem representa uma aprovação da Fundação. O [CI atual](../.github/workflows/ci.yml) continua dedicado às verificações do projeto.

## Antes da primeira solicitação

1. Confirmar a aceitação do projeto pela Fundação, as licenças e os direitos de distribuição de todos os componentes, inclusive os recursos visuais. A MIT do código não concede direitos sobre a marca ou as artes. Não incluir componentes externos na assinatura do launcher.
2. Consultar as [condições da Fundação](https://signpath.org/terms). Documentar a reputação do projeto e a versão disponível para download. Confirmar se as consultas de rede exigem mostrar a política de privacidade e oferecer controles durante a instalação. Conferir os avisos de alterações no sistema e o desinstalador.
3. Conferir os grupos da [Code signing policy](../CODE_SIGNING_POLICY.md), exigir autenticação multifator e identificar os aprovadores. Incluir o link **Code signing policy** na página inicial, nos downloads e nas notas de lançamento. Atualizar a atribuição apenas se o serviço estiver ativo.
4. Vincular o repositório ao sistema de build confiável GitHub.com na SignPath. Se a avaliação do log de auditoria for exigida, autorizar o aplicativo GitHub da SignPath apenas no repositório necessário. Restringir a origem ao repositório, ao workflow e à referência protegida que passaram por revisão.
5. Configurar o nome de produto e a mesma versão nos binários da compilação. Restringir a configuração do artefato ao instalador próprio esperado. Validar a estrutura ZIP gerada por padrão pelo GitHub, com raiz `zip-file`. Se a aplicação interna também precisar de Authenticode, planejar a assinatura dela antes de criar o instalador. Assinar o pacote externo não assina automaticamente os arquivos contidos nele.

## Rascunho de release manual

A equipe deverá revisar e fixar as revisões completas das ações, habilitar um ambiente protegido e validar a conclusão do CI no mesmo commit. Usar somente agentes hospedados pelo GitHub em todos os jobs até a solicitação. Não aceitar como entrada um arquivo fornecido pelo operador ou por um fork. O ambiente de assinatura deve exigir revisão e dispor apenas da permissão de solicitar, sem autorização para aprovar.

```yaml
name: Release candidate
on:
  workflow_dispatch:
permissions:
  contents: read
  actions: read

jobs:
  build:
    if: github.repository == 'rede-tucano/tucano-launcher' && github.ref == 'refs/heads/main' && github.ref_protected
    runs-on: windows-latest
    outputs:
      artifact_id: ${{ steps.unsigned.outputs.artifact-id }}
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - uses: actions/setup-node@v4
        with:
          node-version: 22
      - run: rustup toolchain install stable --profile minimal --component rustfmt,clippy
      - run: rustup default stable
      - run: npm ci
      - run: npm run typecheck
      - run: npm run lint
      - run: npm test
      - run: npm run build
      - run: cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
      - run: cargo check --manifest-path src-tauri/Cargo.toml --all-targets
      - run: cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
      - run: cargo test --manifest-path src-tauri/Cargo.toml --all-targets
      - run: node scripts/build-windows.mjs --local
      - id: unsigned
        uses: actions/upload-artifact@v7
        with:
          name: unsigned-nsis
          path: src-tauri/target/release/bundle/nsis/*-setup.exe
          if-no-files-found: error
          retention-days: 1

  request:
    needs: build
    runs-on: windows-latest
    environment: signing
    steps:
      - uses: signpath/github-action-submit-signing-request@v3
        with:
          api-token: ${{ secrets.SIGNPATH_API_TOKEN }}
          organization-id: ${{ vars.SIGNPATH_ORGANIZATION_ID }}
          project-slug: ${{ vars.SIGNPATH_PROJECT_SLUG }}
          signing-policy-slug: ${{ vars.SIGNPATH_SIGNING_POLICY_SLUG }}
          github-artifact-id: ${{ needs.build.outputs.artifact_id }}
          wait-for-completion: true
          output-artifact-directory: signed
```

O exemplo referencia nomes de configuração futuros, sem valores. O parâmetro `--local` do script existente desativa a assinatura e a geração de artefatos do atualizador. O build do exemplo roda no GitHub. Em repositório público, os artefatos de Actions podem ser baixados antes da assinatura. Não executar este fluxo com um arquivo sob investigação, material privado ou conteúdo não liberado para distribuição pública.

## Depois da aprovação manual

Este esboço termina no download para o agente efêmero. Antes de ativá-lo, definir como reter o resultado aprovado e validar o editor, a cadeia de confiança, a versão e o hash do instalador. A assinatura Ed25519 do atualizador deve ser feita sobre o instalador final, depois do Authenticode. Manter a chave do atualizador fora do workflow. Impedir publicação automática e revisar separadamente a liberação.

Referências oficiais — [Integração com GitHub](https://docs.signpath.io/trusted-build-systems/github) · [Ação da SignPath](https://github.com/SignPath/github-action-submit-signing-request) · [Candidatura](https://signpath.org/apply).
