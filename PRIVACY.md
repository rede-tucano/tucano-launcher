# Privacidade do Tucano Cobblemon Launcher

Esta política cobre o aplicativo para Windows. O servidor de jogo, os mods, o site e os serviços externos têm seus próprios fluxos de dados. O launcher não inclui anúncios, loja ou telemetria de uso.

## Conta e dados locais

O launcher guarda no computador as preferências, os perfis e os arquivos da instância. Uma conta offline usa o nick escolhido. Quando o acesso Microsoft está disponível, você se autentica no navegador da Microsoft. Os dados de acesso e renovação da sessão ficam no Cofre de Credenciais do Windows. O launcher não pede nem armazena sua senha da Microsoft ou do servidor.

O modo de conta offline ainda usa a rede para recursos como atualizações, preparação do jogo e consulta ao servidor. O acesso ao servidor ocorre dentro do jogo.

## Avatares opcionais

Em **Ajustes → Privacidade → Mostrar avatares dos jogadores**, você controla as consultas externas.

- Com a opção ativa, o launcher consulta a Mojang com o nick local para descobrir o identificador da conta (UUID).
- O [MCHeads](https://mc-heads.net/privacy) recebe esse UUID ou o da conta Microsoft ativa, além dos UUIDs dos demais jogadores exibidos. Os serviços consultados recebem o endereço IP da conexão.
- O cache local vale por até 24 horas. O launcher remove arquivos vencidos na leitura seguinte ou na próxima inicialização. Desativar a opção interrompe novas consultas e apaga esse cache. Se aparecer um erro de limpeza, tente novamente.

## Conexões necessárias para os recursos utilizados

Ao verificar versões, consultar o estado do servidor ou baixar arquivos, o launcher se conecta aos serviços da Rede Tucano e às origens dos arquivos solicitados. Cada destino pode receber o endereço IP, a hora e os detalhes técnicos da solicitação, como o recurso ou a versão pedida.

| Recurso | Serviços e informações de privacidade |
| --- | --- |
| Autenticação, perfis e arquivos do Minecraft | [Microsoft, Xbox e Mojang](https://privacy.microsoft.com/privacystatement) |
| Instalação do Java | [Eclipse Adoptium](https://www.eclipse.org/legal/privacy/) e [GitHub](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) |
| Preparação do jogo e do modpack | [Fabric](https://fabricmc.net/), [Modrinth](https://modrinth.com/legal/privacy) e a distribuição da Rede Tucano pela [Cloudflare](https://www.cloudflare.com/privacypolicy/) |

Abrir um link externo, como o [GitBook](https://gitbook.com/docs/policies/privacy-and-security/statement) ou o [Discord](https://discord.com/privacy), também conecta você ao serviço escolhido.

## Falhas e atendimento

O launcher analisa as falhas localmente. O log bruto fica no computador. **Copiar relatório para o Discord** coloca um resumo na área de transferência com o diagnóstico predefinido, as versões e o código de saída quando disponível. Você decide se vai compartilhar esse texto. Revise o conteúdo antes de enviá-lo.

Para solicitar informações, correção ou exclusão de dados sob responsabilidade da equipe, peça atendimento privado no [Discord da Rede Tucano](https://discord.gg/XRfkPp4RxX). Não envie senhas, arquivos de sessão ou logs completos. Para comunicar uma vulnerabilidade, consulte [SECURITY.md](SECURITY.md).
