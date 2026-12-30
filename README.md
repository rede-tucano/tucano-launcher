# Tucano Cobblemon Launcher

Launcher para jogar Cobblemon na Rede Tucano com Minecraft 1.21.1 e Fabric no Windows x64.
Ele prepara o Java e o modpack em uma instância própria, fora da pasta `.minecraft`.

## Beta

Quem participa do [Discord da Rede Tucano](https://discord.gg/XRfkPp4RxX) já pode testar o launcher.
Baixe o instalador na [página oficial](https://tucano-launcher-download.pages.dev).
Na versão Beta, o SmartScreen pode mostrar um aviso de fornecedor desconhecido porque o instalador ainda não tem certificado comercial do Windows. Se tiver dúvida sobre a origem do arquivo, interrompa a instalação e procure a equipe.

## Segurança e privacidade

- No modo offline basta escolher um nick. O launcher não coleta senhas da Microsoft nem do servidor. O login Microsoft, quando habilitado, ocorre no navegador oficial. A Rede Tucano não armazena essas senhas em servidor próprio do launcher.
- O launcher valida a assinatura Ed25519 do manifesto antes de usar os hashes SHA-256 dos arquivos. O atualizador verifica a assinatura Ed25519 do instalador antes de executá-lo.
- O relatório de falha copiado inclui um diagnóstico predefinido, a versão do jogo e do launcher e o código de saída, quando disponível. O log bruto fica no computador.
- Em Privacidade, você decide sobre as consultas externas para avatares. Elas podem compartilhar nick, UUID e endereço IP com os serviços indicados na tela.

## Code signing policy

Consulte a [Code signing policy](CODE_SIGNING_POLICY.md), a [política de privacidade](PRIVACY.md), o [canal de segurança](SECURITY.md) e a [licença MIT do código](LICENSE). A [integração com a SignPath](docs/SIGNPATH.md) está em planejamento. O projeto ainda não recebeu um certificado da Fundação.

## Para quem contribui

Use Windows x64 com Node.js 22.12 ou superior, npm, Rust estável, Visual Studio Build Tools com C++ e Windows SDK, e WebView2.
Na raiz do projeto, execute os passos abaixo em um ambiente de desenvolvimento.

```text
npm ci
npm run typecheck
npm run lint
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo check --manifest-path src-tauri/Cargo.toml --all-targets
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --all-targets
```

Para desenvolvimento use `npm run tauri -- dev`. Para gerar um NSIS local sem assinatura, use `node scripts/build-windows.mjs --local`. O script remapeia os caminhos de compilação. Não distribua builds de teste.

A interface está em `src/`, o núcleo Rust em `src-tauri/` e os contratos e exemplos em `contracts/v1/`. As fontes vêm dos pacotes Fontsource. As ferramentas privadas de preparação e assinatura do modpack não são necessárias para compilar ou verificar o cliente.

O workflow de integração contínua apenas valida o código. Releases oficiais deste projeto só serão geradas pelo GitHub Actions depois que a assinatura estiver configurada e a revisão de segurança for concluída.

## Suporte

Para bugs, informe a versão e os passos no [Discord](https://discord.gg/XRfkPp4RxX). Para vulnerabilidades, siga a [política de segurança](SECURITY.md).

## Licença e marca

A [licença MIT](LICENSE) cobre apenas o código-fonte. A marca Rede Tucano, o nome do launcher, os ícones e a arte visual, incluindo `hero.jpg`, ficam fora da licença. Os direitos pertencem aos respectivos titulares. A licença não permite usar a identidade da Rede Tucano para apresentar clones ou distribuições de terceiros como oficiais.
