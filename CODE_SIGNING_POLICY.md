# Code signing policy

O [Tucano Cobblemon Launcher](https://github.com/rede-tucano/tucano-launcher) é um cliente gratuito para Windows. Ele prepara Java, instala e atualiza o modpack em uma instância própria e inicia o jogo. O cliente não inclui loja, VIP, anúncios ou cobrança. Eventuais ofertas do servidor Rede Tucano pertencem ao servidor ou ao site e ficam fora do launcher e do escopo desta política.

## Estado da assinatura

O atualizador verifica a assinatura Ed25519 do instalador. O launcher também verifica o manifesto assinado do modpack e os hashes dos arquivos. Essas verificações têm finalidade diferente da identificação do editor pelo Windows.

O projeto ainda não recebeu aprovação da SignPath Foundation. Não há certificado da Fundação em uso. Caso o projeto seja aceito, a atribuição aplicável aos lançamentos assinados será “Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)”.

## Responsabilidades

Esta política define os grupos por permissão no [repositório oficial](https://github.com/rede-tucano/tucano-launcher). Antes da primeira solicitação, a organização deverá conferir os membros de cada grupo, os acessos e a autenticação multifator no GitHub e na SignPath.

| Papel | Responsáveis | Dever |
| --- | --- | --- |
| Autores | Mantenedores com permissão de escrita no repositório | Manter o código, as dependências e os scripts de compilação. |
| Revisores | Mantenedores autorizados a aprovar alterações no repositório | Revisar cada contribuição externa e conferir mudanças de dependências, de compilação e de CI antes da integração. |
| Aprovadores | [Proprietários da organização](https://github.com/orgs/rede-tucano/people?query=role%3Aowner) designados na política de assinatura | Conferir a origem, a revisão e os resultados de segurança e autorizar manualmente cada solicitação. |

A equipe responsável pelo repositório deve manter o controle do processo. A permissão de escrita, por si só, não autoriza a assinatura.

## Condições para assinar

- Restrinja a assinatura aos binários próprios do launcher produzidos a partir de uma revisão identificável do repositório público, em ambiente de CI verificável. Exclua builds locais, mods, Java, o jogo e binários de terceiros das solicitações de assinatura.
- Confira a licença e a autorização de distribuição dos componentes e das artes, o nome do produto, a versão, a origem do artefato e os testes do mesmo commit.
- Suspenda a liberação enquanto houver detecção de segurança sem esclarecimento ou falha de verificação. Investigue relatos com os fornecedores e comunique qualquer uso indevido aos responsáveis pela assinatura.
- Confira a assinatura do Windows no arquivo recebido. A assinatura do atualizador e o hash de distribuição devem corresponder aos bytes finais entregues aos jogadores.

Consulte a [política de privacidade](PRIVACY.md), o [canal de segurança](SECURITY.md), a [licença do código](LICENSE) e o [plano de integração](docs/SIGNPATH.md).
