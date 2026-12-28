//! The fixed texts of the engine and of its own modules, in European
//! Portuguese. A text not listed here, such as one from a module of the person
//! or from a tool's own rules, is shown as it is written.

use rustcry_core::finding::Finding;

const PORTUGUESE: &[(&str, &str)] = &[
    // Why a call to the AI's tools failed.
    (
        "For does_not_hold, give the file and line you read that shows why.",
        "Para does_not_hold, indica o ficheiro e a linha que leste e que mostram porquê.",
    ),
    (
        "For does_not_hold, give a file name and a line numbered 1 or more.",
        "Para does_not_hold, indica um ficheiro e uma linha a partir de 1.",
    ),
    (
        "The arguments of this tool are not as described.",
        "Os argumentos da ferramenta não correspondem à sua descrição.",
    ),
    (
        "suspect takes: file (text), line and cwe (numbers), title, impact, \
         confirm and change (text), severity and certainty (high, medium or low).",
        "A ferramenta suspect recebe file (texto), line e cwe (números), title, impact, \
         confirm e change (texto), severity e certainty (high, medium ou low).",
    ),
    (
        "Content is not given until a check for secrets has covered the files as they are now. \
         You may ask for one with request_check.",
        "O conteúdo só é enviado depois de uma verificação de segredos nos ficheiros como estão agora. \
         Podes pedi-la com request_check.",
    ),
    (
        "That folder holds logins and keys. Nothing of it is given.",
        "Essa pasta guarda credenciais e chaves. Nenhum conteúdo é enviado.",
    ),
    (
        "That is not a text file that can be read, or it is too large.",
        "Não é um ficheiro de texto legível ou é demasiado grande.",
    ),
    (
        "There is no such file in the project.",
        "Não há nenhum ficheiro com esse nome no projeto.",
    ),
    (
        "No single finding has that id.",
        "Esse identificador não corresponde a uma única falha.",
    ),
    (
        "There is no such module: ask for modules.",
        "Esse módulo não existe. Pede a lista com modules.",
    ),
    (
        "That module does not look for flaws.",
        "Esse módulo não procura falhas.",
    ),
    (
        "The file of that suspicion did not change since it was kept: it stands, and there is \
         nothing to confirm.",
        "O ficheiro dessa suspeita não mudou desde que foi guardada. A suspeita mantém-se.",
    ),
    (
        "Read that line first: use read before keeping a suspicion or assessing a finding.",
        "Usa read para ler essa linha antes de guardar uma suspeita ou avaliar uma falha.",
    ),
    ("Podman could not be found.", "Não se encontrou o Podman."),
    (
        "Podman is installed but could not be used.",
        "O Podman está instalado, mas não pôde ser usado.",
    ),
    (
        "No tool is installed. The person can install them.",
        "Não há ferramentas instaladas. A pessoa pode instalá-las.",
    ),
    (
        "Give a reason or text to keep.",
        "Indica uma razão ou escreve o texto a guardar.",
    ),
    (
        "The text is too long to keep.",
        "O texto é demasiado longo para ser guardado.",
    ),
    (
        "The engine could not use its data folder.",
        "O motor não conseguiu usar a sua pasta de dados.",
    ),
    (
        "Another session is using this project's memory.",
        "Outra sessão está a usar a memória deste projeto.",
    ),
    (
        "The engine could not use this project's memory.",
        "O motor não conseguiu usar a memória deste projeto.",
    ),
    (
        "The engine could not open the project folder.",
        "O motor não conseguiu abrir a pasta do projeto.",
    ),
    (
        "A configured rule pack folder does not exist.",
        "Uma das pastas configuradas para pacotes de regras não existe.",
    ),
    (
        "The engine could not load a rule pack.",
        "O motor não conseguiu carregar um pacote de regras.",
    ),
    (
        "The engine could not load a module.",
        "O motor não conseguiu carregar um módulo.",
    ),
    (
        "The module changed since it was shown.",
        "O módulo mudou desde que foi mostrado.",
    ),
    (
        "The engine's data folder is inside the project.",
        "A pasta de dados do motor está dentro do projeto.",
    ),
    ("Only the person can do that.", "Só a pessoa pode fazê-lo."),
    (
        "The finding was not rejected.",
        "A falha não foi rejeitada.",
    ),
    (
        "Nothing in the project matches that request.",
        "Nada no projeto corresponde a esse pedido.",
    ),
    (
        "No decision has that id.",
        "Não há nenhuma decisão com esse identificador.",
    ),
    (
        "That decision was rejected or replaced.",
        "Essa decisão foi rejeitada ou substituída.",
    ),
    (
        "The conversation is no longer kept.",
        "A conversa já não está guardada.",
    ),
    (
        "No open record has that id.",
        "Não há nenhum registo aberto com esse identificador.",
    ),
    (
        "Nothing is remembered of this project.",
        "Não há memória deste projeto.",
    ),
    (
        "The tool could not be downloaded.",
        "Não se conseguiu descarregar a ferramenta.",
    ),
    ("The person cancelled.", "A pessoa cancelou."),
    (
        "Nothing more can be kept for this question. Answer with what you have.",
        "Atingiu-se o limite de registos para esta pergunta. Responde com o que já tens.",
    ),
    (
        "Nothing more can be looked at for this question. Keep what you found with suspect, then answer.",
        "Atingiu-se o limite de consultas para esta pergunta. Guarda o que encontraste com suspect e responde.",
    ),
    (
        "The term has to have from 2 to 100 characters.",
        "O termo tem de ter entre 2 e 100 caracteres.",
    ),
    (
        "Ask for a file, with or without a line, or for a finding.",
        "Pede um ficheiro, com ou sem número de linha, ou uma falha.",
    ),
    (
        "Write what there is to keep.",
        "Escreve o que queres guardar.",
    ),
    (
        "Too long to keep: at most 1000 characters.",
        "O texto pode ter até 1000 caracteres.",
    ),
    (
        "The person already said no. Do not ask again for this question.",
        "A pessoa já recusou. Não voltes a pedir nesta pergunta.",
    ),
    (
        "Enough checks for one question. Use what they gave.",
        "Atingiu-se o limite de verificações para esta pergunta. Usa os resultados que já tens.",
    ),
    (
        "The person said no. Nothing was run.",
        "A pessoa recusou. Não se correu nenhuma ferramenta.",
    ),
    (
        "Enough suspicions for one question: keep the gravest.",
        "Atingiu-se o limite de suspeitas para esta pergunta. Guarda as mais graves.",
    ),
    (
        "severity is high, medium or low.",
        "O valor de severity é high, medium ou low.",
    ),
    (
        "certainty is high, medium or low.",
        "O valor de certainty é high, medium ou low.",
    ),
    (
        "verdict is holds, does_not_hold or unsure.",
        "O valor de verdict é holds, does_not_hold ou unsure.",
    ),
    (
        "Write the description in 1 to 2000 characters.",
        "Escreve uma descrição com 1 a 2000 caracteres.",
    ),
    // What stands in place of a secret.
    (
        "[hidden: a secret is on this line]",
        "[escondido: há um segredo nesta linha]",
    ),
    (
        "[hidden: this file changed since a secret was found in it; check again]",
        "[escondido: este ficheiro mudou desde que se achou um segredo nele; verifica outra vez]",
    ),
    // Why a program of the computer cannot be run closed off.
    (
        "bubblewrap (bwrap) is not installed",
        "o bubblewrap (bwrap) não está instalado",
    ),
    (
        "systemd-run is not here to limit what a program may use",
        "não há systemd-run para limitar o que um programa pode gastar",
    ),
    (
        "this system does not let an ordinary user make the closed room",
        "este sistema não deixa um utilizador comum fazer a sala fechada",
    ),
    // What a tool reads while it runs.
    (
        "the text of the files in the copy",
        "o texto dos ficheiros da cópia",
    ),
    (
        "the source files in the copy",
        "os ficheiros de código da cópia",
    ),
    (
        "dependency lists in the copy and the downloaded database",
        "as listas de bibliotecas da cópia e a base de dados descarregada",
    ),
    // Why something is not all covered.
    (
        "the newer content was looked at",
        "viu-se o conteúdo mais recente",
    ),
    ("the rest was not seen", "o resto não foi visto"),
    ("the read budget ran out", "esgotou-se o limite de leitura"),
    (
        "some files were only listed",
        "alguns ficheiros só foram listados",
    ),
    (
        "in folders of libraries or tools, which are not looked into",
        "em pastas de bibliotecas ou de ferramentas, que não são vistas por dentro",
    ),
    (
        "not read when the folder was listed",
        "não lido ao listar a pasta",
    ),
    ("larger than the size limit", "maior do que o limite"),
    (
        "past the total size limit of the copy",
        "acima do limite total da cópia",
    ),
    (
        "could not be written into the copy",
        "não se pôde escrever na cópia",
    ),
    ("could not be opened again", "não se pôde abrir outra vez"),
    (
        "changing while it was copied",
        "a mudar enquanto era copiado",
    ),
    (
        "the exit code and the report disagree",
        "o código de saída e o relatório não batem certo",
    ),
    (
        "the tool wrote errors: a part may not have been looked at",
        "a ferramenta deu erros: uma parte pode não ter sido vista",
    ),
    (
        "a part of the report could not be read",
        "uma parte do relatório não se pôde ler",
    ),
    (
        "a part of the report lists no results",
        "uma parte do relatório não traz resultados",
    ),
    (
        "the tool says it did not finish",
        "a ferramenta diz que não acabou",
    ),
    // What the engine says of its own lines of the map.
    (
        "Data and how parts connect",
        "Dados e como as partes se ligam",
    ),
    ("Who is allowed to do what", "Quem pode fazer o quê"),
    ("Module files of yours", "Ficheiros de módulos teus"),
    (
        "nothing installed reads this yet",
        "nada do que está instalado lê isto ainda",
    ),
    ("no module for this yet", "ainda não há módulo para isto"),
    ("no files of its own", "sem ficheiros próprios"),
    (
        "what could not be read was not looked at",
        "o que não se pôde ler não foi visto",
    ),
    (
        "the folder was not listed in full",
        "a pasta não foi listada por inteiro",
    ),
    // Notes on a finding that was rejected before.
    (
        "you rejected it before; its file changed since, so check again to see whether that still holds",
        "já o rejeitaste; o ficheiro mudou desde então, verifica outra vez para ver se ainda é assim",
    ),
    (
        "you rejected it before; what it was about changed, so it is open again",
        "já o rejeitaste; aquilo de que falava mudou, por isso está aberto outra vez",
    ),
    // What stops the engine.
    ("Podman was not found", "não encontrei o Podman"),
    (
        "Podman runs as administrator; run rustcry without sudo",
        "o Podman está a correr como administrador; corre o rustcry sem sudo",
    ),
    (
        "cancelled; what had already finished is kept",
        "interrompido; o que já tinha acabado fica guardado",
    ),
    (
        "cancelled before it finished",
        "interrompido antes de acabar",
    ),
    ("say why it is rejected", "diz porque o rejeitas"),
    (
        "write what there is to keep",
        "escreve o que há para guardar",
    ),
    (
        "nothing is remembered of that folder",
        "não há nada guardado desta pasta",
    ),
    (
        "reject this one if that still holds",
        "rejeita este se ainda for assim",
    ),
    // What an address of the person's own answered.
    (
        "The answer says which software runs the application.",
        "A resposta diz que programa corre a aplicação.",
    ),
    (
        "A cookie can be read by the scripts of the page (no HttpOnly).",
        "Um cookie pode ser lido pelos scripts da página (falta HttpOnly).",
    ),
    (
        "A cookie is not kept from being sent by other sites (no SameSite=Lax or Strict).",
        "Um cookie não está protegido de ser enviado por outros sites (falta SameSite=Lax ou Strict).",
    ),
    (
        "A made-up site was let in to read the answers with the session of who visits.",
        "Um site inventado foi autorizado a ler as respostas com a sessão de quem visita.",
    ),
    (
        "Every site and the session are both allowed, which browsers refuse.",
        "Permite todos os sites e também a sessão, o que os navegadores recusam.",
    ),
    (
        "A browser may take the answer for another kind of file (no nosniff).",
        "O navegador pode tomar a resposta por outro tipo de ficheiro (falta nosniff).",
    ),
    (
        "The page does not limit which scripts may run in it (no Content-Security-Policy).",
        "A página não limita que scripts podem correr nela (falta Content-Security-Policy).",
    ),
    (
        "Another site can show the page inside its own and steer clicks.",
        "Outro site pode mostrar a página dentro da sua e desviar cliques.",
    ),
    (
        "not an address: write it as http://localhost:8000/page",
        "isso não é um endereço: escreve como http://localhost:8000/pagina",
    ),
    (
        "https addresses cannot be looked at yet",
        "ainda não sei ver endereços https",
    ),
    (
        "only addresses of this machine or of your private network are looked at: localhost, or a private address in numbers",
        "só vejo endereços deste computador ou da tua rede privada: localhost, ou um endereço privado em números",
    ),
    (
        "what answered there is not a web server",
        "o que respondeu ali não é um servidor web",
    ),
    (
        "folders of libraries and built files are looked at only in part",
        "as pastas de bibliotecas e de ficheiros gerados só se veem em parte",
    ),
    (
        "The page's script policy lets any script, or any written in the page, run.",
        "A política de scripts da página deixa correr qualquer script, ou qualquer um escrito nela.",
    ),
    (
        "This answer is not a page that is shown, so the protections of pages were not checked.",
        "Esta resposta não é uma página que se mostre: as proteções de páginas não foram verificadas.",
    ),
    (
        "This answer is not an HTML page, so the protections of pages were not checked.",
        "Esta resposta não é uma página HTML: as proteções de páginas não foram verificadas.",
    ),
    (
        "Turn off the version banner of the server or framework.",
        "Desliga o anúncio da versão no servidor ou na base da aplicação.",
    ),
    (
        "Mark the cookie HttpOnly where it is set.",
        "Marca o cookie como HttpOnly onde ele é criado.",
    ),
    (
        "Add SameSite=Lax or Strict where the cookie is set.",
        "Junta SameSite=Lax ou Strict onde o cookie é criado.",
    ),
    (
        "Let in only your own sites, from a fixed list; never repeat the one that asks.",
        "Deixa entrar só os teus sites, de uma lista fixa; nunca repitas o que pergunta.",
    ),
    (
        "Name the sites that may ask with the session, or do not allow the session.",
        "Diz que sites podem perguntar com a sessão, ou não permitas a sessão.",
    ),
    (
        "Send the header X-Content-Type-Options: nosniff.",
        "Envia o cabeçalho X-Content-Type-Options: nosniff.",
    ),
    (
        "Send a Content-Security-Policy that starts from default-src 'self'.",
        "Envia um Content-Security-Policy que comece em default-src 'self'.",
    ),
    (
        "Take * and 'unsafe-inline' out of the script policy, or use nonces.",
        "Tira * e 'unsafe-inline' da política de scripts, ou usa nonces.",
    ),
    (
        "Add frame-ancestors 'none' (or 'self') to the Content-Security-Policy.",
        "Junta frame-ancestors 'none' (ou 'self') ao Content-Security-Policy.",
    ),
    (
        "The application hands out its version history (/.git): the code, and what was ever in it, can be taken.",
        "A aplicação entrega o /.git: pode levar-se o código e o seu histórico.",
    ),
    (
        "Do not serve the folder that holds .git, or refuse every name that starts with a dot.",
        "Não sirvas a pasta que tem o .git, ou recusa todos os nomes começados por ponto.",
    ),
    (
        "The application hands out its settings file (/.env), where passwords and keys are usually kept.",
        "A aplicação entrega o /.env, onde costumam estar palavras-passe e chaves.",
    ),
    (
        "Move it out of the served folder, and change every password and key it held.",
        "Tira-o da pasta servida e muda todas as palavras-passe e chaves que lá estavam.",
    ),
    (
        "/.env and /.git are only asked of this machine: use localhost",
        "O /.env e o /.git só se pedem a este computador: usa localhost",
    ),
    // A key the help names.
    ("Mouse wheel", "Roda do rato"),
    ("text without /", "texto sem /"),
    // Why the AI cannot be used, or was stopped.
    (
        "the codex program was not found; install it, or set RUSTCRY_CODEX to its absolute path",
        "não encontrei o programa codex; instala-o, ou indica em RUSTCRY_CODEX o caminho completo",
    ),
    (
        "the codex program that was found is inside the analysed project, so it is not run",
        "o programa codex encontrado está dentro do projeto analisado, por isso não é corrido",
    ),
    (
        "the folder of the project cannot be opened",
        "não se pode abrir a pasta do projeto",
    ),
    (
        "the folder for temporary files has no usable name",
        "a pasta dos ficheiros temporários não tem um nome que sirva",
    ),
    (
        "the codex program has no input or output",
        "o programa codex não tem entrada nem saída",
    ),
    (
        "this codex does not confirm that it loaded no instructions of its own, so nothing was sent to it",
        "este codex não confirma que não carregou instruções próprias, por isso não se lhe enviou nada",
    ),
    (
        "codex ran a hook of its own settings",
        "o codex correu um comando automático (hook) das definições dele",
    ),
    (
        "codex would read its settings from the analysed project, or from a folder that is not absolute; set CODEX_HOME to a folder outside the project",
        "o codex iria ler as definições dele no projeto analisado, ou numa pasta sem caminho completo; indica em CODEX_HOME uma pasta fora do projeto",
    ),
    // Why a tool cannot run.
    ("its image is not here", "falta a imagem"),
    (
        "its data was never downloaded",
        "os dados nunca foram descarregados",
    ),
    (
        "its data is of another version of the module",
        "os dados são de outra versão do módulo",
    ),
    (
        "the volume that held its data is gone",
        "o volume que tinha os dados já não existe",
    ),
    (
        "its program is for another kind of machine",
        "o programa é para outro tipo de máquina",
    ),
    ("it is not running", "o programa não está a correr"),
    (
        "it sent a message that is too large",
        "mandou uma mensagem grande demais",
    ),
    (
        "it did not speak the expected protocol",
        "não respondeu como se esperava",
    ),
    ("its program ended", "o programa dela terminou"),
    (
        "the folder the AI works in (ai-room, in the data folder of RustCry) is a link or not a folder; remove it and try again",
        "a pasta onde a IA trabalha (ai-room, na pasta de dados do RustCry) é uma ligação ou não é uma pasta; remove-a e tenta outra vez",
    ),
    (
        "the folder the AI works in (ai-room, in the data folder of RustCry) belongs to another user; remove it and try again",
        "a pasta onde a IA trabalha (ai-room, na pasta de dados do RustCry) é de outro utilizador; remove-a e tenta outra vez",
    ),
    (
        "the folder the AI works in (ai-room, in the data folder of RustCry) has files in it; empty it and try again",
        "a pasta onde a IA trabalha (ai-room, na pasta de dados do RustCry) tem ficheiros; esvazia-a e tenta outra vez",
    ),
    (
        "the folder the AI works in (ai-room, in the data folder of RustCry) cannot be made or read",
        "não se pôde criar ou ler a pasta onde a IA trabalha (ai-room, na pasta de dados do RustCry)",
    ),
    (
        "it did not stop asking for tools",
        "não parou de pedir ferramentas",
    ),
    ("it answered nothing", "não respondeu nada"),
    ("it stopped before answering", "parou antes de responder"),
    ("it started no conversation", "não começou nenhuma conversa"),
    ("no reason was given", "não disse porquê"),
    (
        "this codex does not confirm that the AI has only the tools of RustCry, so nothing was sent to it",
        "este codex não confirma que a IA só tem as ferramentas do RustCry, por isso não se lhe enviou nada",
    ),
    (
        "codex loaded instructions of its own from files, so nothing was sent to it",
        "o codex carregou instruções próprias de ficheiros, por isso não se lhe enviou nada",
    ),
    (
        "codex did not keep the read-only rules it was given, so nothing was sent to it",
        "o codex não respeitou as regras de só leitura, por isso não se lhe enviou nada",
    ),
    (
        "the claude program was not found; install it, or set RUSTCRY_CLAUDE to its absolute path",
        "não encontrei o programa claude; instala-o, ou indica em RUSTCRY_CLAUDE o caminho completo",
    ),
    (
        "the claude program that was found is inside the analysed project, so it is not run",
        "o programa claude encontrado está dentro do projeto analisado, por isso não é corrido",
    ),
    (
        "the claude program has no input or output",
        "o programa claude não tem entrada nem saída",
    ),
    (
        "claude would read its settings from the analysed project, or from a folder that is not absolute; set CLAUDE_CONFIG_DIR to a folder outside the project",
        "o claude iria ler as definições dele no projeto analisado, ou numa pasta sem caminho completo; indica em CLAUDE_CONFIG_DIR uma pasta fora do projeto",
    ),
    (
        "claude could not reach the tools of RustCry",
        "o claude não chegou às ferramentas do RustCry",
    ),
    (
        "its service is overloaded: try again in a moment",
        "o serviço está sobrecarregado: tenta daqui a pouco",
    ),
    (
        "the connection to its service failed: try again",
        "a ligação ao serviço falhou: tenta outra vez",
    ),
    (
        "claude does not say which tools it has",
        "o claude não diz que ferramentas tem",
    ),
    (
        "claude ran a hook of its own settings",
        "o claude correu um comando automático (hook) das definições dele",
    ),
    (
        "claude answered before saying which tools it has",
        "o claude respondeu antes de dizer que ferramentas tem",
    ),
    (
        "claude asked for something that is not one of its tools",
        "o claude pediu uma coisa que não é das suas ferramentas",
    ),
    (
        "the tools could not be sent to it",
        "não se lhe puderam enviar as ferramentas",
    ),
    // What the engine looks at.
    ("Files", "Ficheiros"),
    ("Languages", "Linguagens"),
    ("What starts by itself", "O que arranca sozinho"),
    ("Secrets left in files", "Segredos deixados em ficheiros"),
    (
        "Known flaws in dependencies",
        "Falhas conhecidas nas bibliotecas",
    ),
    ("Risky patterns in code", "Padrões arriscados no código"),
    (
        "Addresses the program answers",
        "Endereços a que o programa responde",
    ),
    ("Functions and classes", "Funções e classes"),
    ("every file was read", "todos os ficheiros foram lidos"),
    (
        "for the known kinds of setting only",
        "só para os tipos de definição conhecidos",
    ),
    (
        "known formats, in the files and archives as they are now; version history is not read",
        "formatos conhecidos, nos ficheiros e arquivos como estão agora; o histórico de versões não é lido",
    ),
    (
        "only dependency lists it recognises, and versions they fix",
        "só as listas de bibliotecas que reconhece, com versões fixas",
    ),
    (
        "a few rules of our own, for some languages only",
        "algumas regras nossas, só para algumas linguagens",
    ),
    (
        "only the frameworks the tool recognises",
        "só as bases de aplicação que a ferramenta reconhece",
    ),
    (
        "functions, types and imports of the languages it has rules for; calls between them are not read",
        "funções, tipos e importações das linguagens para que há regras; as chamadas entre elas não são lidas",
    ),
    // The rules of our own.
    (
        "A command is run through the shell with text built at run time.",
        "É executado um comando na consola do sistema com texto montado durante a execução.",
    ),
    (
        "A database query is built by joining text; pass the values separately instead.",
        "Uma consulta à base de dados é montada juntando texto; passa os valores à parte.",
    ),
    (
        "A database query is built by joining text; use a prepared statement instead.",
        "Uma consulta à base de dados é montada juntando texto; usa uma consulta preparada.",
    ),
    (
        "Text is run as code; if any of it comes from a user, they control the program.",
        "Texto é executado como código; se parte vier de um utilizador, ele controla o programa.",
    ),
    (
        "The server's certificate is not checked, so the connection can be intercepted.",
        "O certificado do servidor não é verificado, por isso a ligação pode ser intercetada.",
    ),
    (
        "The token's signature is not checked, so anyone can write one.",
        "A assinatura do token não é verificada, por isso qualquer pessoa pode criar um.",
    ),
    // Secrets.
    (
        "A key, password or token written in a file.",
        "Uma chave, palavra-passe ou token escrito num ficheiro.",
    ),
    (
        "Whoever can read the file, or a copy of the project, can use it in your name.",
        "Quem puder ler o ficheiro, ou uma cópia do projeto, pode usá-lo em teu nome.",
    ),
    (
        "Revoke or change the key first, then take it out of the file and keep it outside the project. Removing the line alone is not enough if the project was ever shared.",
        "Primeiro anula ou troca a chave; depois tira-a do ficheiro e guarda-a fora do projeto. Apagar só a linha não chega se o projeto já foi partilhado.",
    ),
    (
        "Run the check again, and confirm with the provider that the old key no longer works.",
        "Volta a verificar e confirma junto do fornecedor que a chave antiga já não funciona.",
    ),
    // Dependencies.
    (
        "A library the project depends on has a publicly known flaw in the version listed.",
        "Uma biblioteca que o projeto usa tem, nesta versão, uma falha conhecida publicamente.",
    ),
    (
        "The flaw is documented, so it can be looked for. Whether your program reaches it depends on how it uses the library.",
        "A falha está documentada, por isso pode ser procurada. Se o teu programa lá chega depende de como usa a biblioteca.",
    ),
    (
        "Update the library to a fixed version and run your own tests.",
        "Atualiza a biblioteca para uma versão corrigida e corre os teus testes.",
    ),
    (
        "Run the check again after the dependency list has the new version.",
        "Volta a verificar depois de a lista de bibliotecas ter a versão nova.",
    ),
    // Patterns.
    (
        "A way of writing code that often leads to a flaw.",
        "Uma forma de escrever código que costuma dar origem a falhas.",
    ),
    (
        "It is a sign, not a proof: it depends on where the data comes from.",
        "É um sinal, não uma prova: depende de onde vêm os dados.",
    ),
    (
        "Follow the message of the result, and never build commands or code from data that others can choose.",
        "Segue a mensagem do resultado e nunca montes comandos ou código com dados que outros possam escolher.",
    ),
    (
        "Read the code, then run the check again.",
        "Lê o código e volta a verificar.",
    ),
    // Addresses.
    (
        "An address the program appears to answer, with the parameters it takes.",
        "Um endereço a que o programa parece responder, com os parâmetros que aceita.",
    ),
    (
        "Every address is a door: each one needs a decision about who may use it.",
        "Cada endereço é uma porta: para cada um tem de se decidir quem pode usá-lo.",
    ),
    (
        "Nothing to fix by itself. Remove addresses you do not mean to offer.",
        "Por si só não há nada a corrigir. Retira os endereços que não queres oferecer.",
    ),
    (
        "Compare the list with what you expect the program to offer.",
        "Compara a lista com o que esperas que o programa ofereça.",
    ),
];

pub fn portuguese(text: &str) -> Option<&'static str> {
    PORTUGUESE
        .iter()
        .find(|(english, _)| *english == text)
        .map(|(_, portuguese)| *portuguese)
}

/// The title of a result, in Portuguese where we can say it. The secrets tool
/// writes a different sentence for each format it knows, so one of ours stands
/// for them all and the name of the format follows.
pub fn title(finding: &Finding) -> String {
    if finding.module == "gitleaks" {
        return format!(
            "Chave, palavra-passe ou token escrito num ficheiro ({}).",
            finding.rule
        );
    }
    portuguese(&finding.title)
        .unwrap_or(&finding.title)
        .to_owned()
}

/// Sentences the engine builds around a number or a name: what comes before
/// and after it, in English and in Portuguese. The first that fits is taken.
const AROUND: &[(&str, &str, &str, &str)] = &[
    (
        "the last run of ",
        " gave no result",
        "a última execução do ",
        " não deu resultado",
    ),
    (
        "files changed since ",
        " last ran",
        "os ficheiros mudaram desde a última execução do ",
        "",
    ),
    (
        "",
        ", its rules or its data changed since it last ran",
        "o ",
        ", as regras ou os dados mudaram desde a última execução",
    ),
    (
        "",
        " has not been run: rustcry check",
        "o ",
        " ainda não foi corrido: rustcry check",
    ),
    (
        "install the module first: rustcry modules install ",
        "",
        "instala primeiro o módulo: /install ",
        "",
    ),
    (
        "cannot tell whether ",
        " is installed: rustcry doctor",
        "não foi possível saber se o ",
        " está instalado: /doctor",
    ),
    ("", " has not been run", "o ", " ainda não foi corrido"),
    (
        "",
        " file(s) here are listed and not given to tools",
        "",
        " ficheiro(s) daqui só estão listados e não são dados às ferramentas",
    ),
    (
        "",
        " file(s) could not be read whole",
        "",
        " ficheiro(s) não se puderam ler por inteiro",
    ),
    (
        "",
        " file(s) could not be read",
        "",
        " ficheiro(s) não se puderam ler",
    ),
    (
        "",
        " file(s) are too large to read",
        "",
        " ficheiro(s) são grandes demais para ler",
    ),
    (
        "",
        " folder(s) could not be looked into",
        "",
        " pasta(s) não se puderam abrir",
    ),
    (
        "",
        " file(s) changed while being copied",
        "",
        " ficheiro(s) mudaram enquanto eram copiados",
    ),
    (
        "",
        " file(s) read as they are now",
        "",
        " ficheiro(s) lidos como estão agora",
    ),
    (
        "",
        " changed or new since",
        "",
        " mudaram ou são novos desde então",
    ),
    ("", " not read whole", "", " não lidos por inteiro"),
    (
        "",
        " result(s) could not be read",
        "",
        " resultado(s) não se puderam ler",
    ),
    (
        "",
        " result(s) point at no single file that was given",
        "",
        " resultado(s) não apontam para um ficheiro dado",
    ),
    (
        "the tool reported ",
        " error(s) while reading",
        "a ferramenta deu ",
        " erro(s) ao ler",
    ),
    (
        "only the first ",
        " results were kept",
        "só os primeiros ",
        " resultados foram guardados",
    ),
    (
        "you rejected the same code in ",
        ", which is gone",
        "já rejeitaste o mesmo código em ",
        ", que já não existe",
    ),
    ("no result from: ", "", "sem resultado de: ", ""),
    ("did not finish: ", "", "não acabou: ", ""),
    (
        "",
        " module file(s) of yours cannot be used",
        "",
        " ficheiro(s) de módulos teus não se podem usar",
    ),
    (
        "",
        " reads the structure of a project: rustcry check",
        "o ",
        " lê a estrutura de um projeto: rustcry check",
    ),
    (
        "no module is called ",
        "",
        "não há nenhum módulo chamado ",
        "",
    ),
    ("not a folder: ", "", "não é uma pasta: ", ""),
    (
        "the claude program could not be started: ",
        "",
        "não se pôde arrancar o programa claude: ",
        "",
    ),
    (
        "the channel for the tools of the AI cannot be made: ",
        "",
        "não se pôde criar o canal das ferramentas da IA: ",
        "",
    ),
    (
        "claude loaded a tool that is not of RustCry (",
        ")",
        "o claude carregou uma ferramenta que não é do RustCry (",
        ")",
    ),
    (
        "claude loaded a plugin (",
        ")",
        "o claude carregou uma extensão (",
        ")",
    ),
    (
        "claude loaded a server that is not of RustCry (",
        ")",
        "o claude carregou um servidor que não é do RustCry (",
        ")",
    ),
    (
        "the codex program could not be started: ",
        "",
        "não se pôde arrancar o programa codex: ",
        "",
    ),
    (
        "no private folder could be made: ",
        "",
        "não se pôde criar uma pasta privada: ",
        "",
    ),
    (
        "the AI did something outside its tools (",
        ")",
        "a IA fez uma coisa fora das suas ferramentas (",
        ")",
    ),
    (
        "the AI asked for something that is not one of its tools (",
        ")",
        "a IA pediu uma coisa que não é uma das suas ferramentas (",
        ")",
    ),
    (
        "not a file or folder of this project: ",
        "",
        "não é um ficheiro nem uma pasta deste projeto: ",
        "",
    ),
    (
        "nothing answered there (",
        ")",
        "não respondeu nada ali (",
        ")",
    ),
    (
        "stopped after ",
        " seconds",
        "parou ao fim de ",
        " segundos",
    ),
    (
        "stopped after ",
        " entries",
        "parou ao fim de ",
        " entradas",
    ),
];

/// Sentences that start with how many. Only a number fits before them.
const COUNTED: &[(&str, &str)] = &[
    (" too large", " grandes demais"),
    (" unreadable", " que não se puderam ler"),
    (" folders not entered", " pastas que não se abriram"),
    (
        " entries in third-party, generated or version control folders",
        " entradas em pastas de terceiros, geradas ou de histórico",
    ),
    (
        " file(s) need a person to read them",
        " ficheiro(s) têm de ser lidos por uma pessoa",
    ),
];

/// How the engine starts to say that there is no tool to run.
const NONE_INSTALLED: &str =
    "no tool is installed; see `rustcry modules` and `rustcry modules install <name>` (";

/// Why something is covered as it is, in Portuguese as far as we know the
/// sentences. What is not known stays as the engine wrote it.
pub fn reason(text: &str) -> String {
    if let Some(known) = portuguese(text) {
        return known.to_owned();
    }
    if let Some(why) = text
        .strip_prefix(NONE_INSTALLED)
        .and_then(|t| t.strip_suffix(')'))
    {
        let why: Vec<String> = why
            .split("; ")
            .map(|one| match one.split_once(": ") {
                Some((module, what)) => {
                    format!("{module}: {}", portuguese(what).unwrap_or(what))
                }
                None => one.to_owned(),
            })
            .collect();
        return format!(
            "nenhuma ferramenta está instalada; vê a aba Ferramentas e /install <nome> ({})",
            why.join("; ")
        );
    }
    // What a module says it covers holds `; ` of its own, so it goes first.
    let mut text = text.to_owned();
    for (english, translated) in PORTUGUESE.iter().filter(|(e, _)| e.len() > 25) {
        text = text.replace(english, translated);
    }
    let (by, rest) = match text.strip_prefix("by ").and_then(|t| t.split_once(": ")) {
        Some((by, rest)) => (Some(by), rest),
        None => (None, text.as_str()),
    };
    let rest: Vec<String> = rest.split("; ").map(part).collect();
    let rest = rest.join("; ");
    let Some(by) = by else {
        return rest;
    };
    let now = by.strip_suffix(", on the files as they are now");
    let mut by = now.unwrap_or(by).to_owned();
    for (english, translated) in [
        (
            "yours, in place of the built-in one",
            "o teu, em vez do que vem incluído",
        ),
        ("data from today", "dados de hoje"),
        ("data from 1 day ago", "dados de há 1 dia"),
    ] {
        by = by.replace(english, translated);
    }
    if let Some((before, after)) = by.split_once("data from ")
        && let Some(after) = after.split_once(" days ago")
    {
        by = format!("{before}dados de há {} dias{}", after.0, after.1);
    }
    let now = if now.is_some() {
        ", nos ficheiros como estão agora"
    } else {
        ""
    };
    format!("pelo {by}{now}: {rest}")
}

/// One sentence among those joined in a reason.
fn part(text: &str) -> String {
    // A run that failed is followed by why, after a colon.
    if let Some((first, why)) = text.split_once(": ")
        && first.starts_with("the last run of ")
    {
        return format!("{}: {}", part(first), part(why));
    }
    if let Some((count, why)) = text
        .strip_suffix(')')
        .and_then(|t| t.split_once(" file(s) not given to it ("))
    {
        let why: Vec<String> = why
            .split(", ")
            .map(|w| match w.split_once(' ') {
                Some((n, w)) => format!("{n} {}", portuguese(w).unwrap_or(w)),
                None => w.to_owned(),
            })
            .collect();
        return format!(
            "{count} ficheiro(s) não lhe foram dados ({})",
            why.join(", ")
        );
    }
    if let Some(known) = portuguese(text) {
        return known.to_owned();
    }
    if let Some((named, total)) = text
        .strip_prefix("guessed from names: ")
        .and_then(|t| t.strip_suffix(" files recognised"))
        .and_then(|t| t.split_once(" of "))
    {
        return format!("pelos nomes: {named} de {total} ficheiros reconhecidos");
    }
    if let Some((count, what)) = text.split_once(' ')
        && count.parse::<u64>().is_ok()
        && let Some((_, translated)) = COUNTED
            .iter()
            .find(|(english, _)| english.trim_start() == what)
    {
        return format!("{count}{translated}");
    }
    AROUND
        .iter()
        .find_map(|(before, after, first, last)| {
            let middle = text.strip_prefix(before)?.strip_suffix(after)?;
            Some(format!("{first}{middle}{last}"))
        })
        .unwrap_or_else(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULES: [&str; 5] = [
        include_str!("../../../../modules/gitleaks/module.toml"),
        include_str!("../../../../modules/noir/module.toml"),
        include_str!("../../../../modules/opengrep/module.toml"),
        include_str!("../../../../modules/osv/module.toml"),
        include_str!("../../../../modules/structure/module.toml"),
    ];

    /// A text of a built-in module that changes must change here too.
    #[test]
    fn every_text_of_our_modules_is_in_portuguese() {
        for source in MODULES {
            let module: toml::Table = toml::from_str(source).unwrap();
            let mut texts: Vec<&str> = ["label", "scope"]
                .iter()
                .filter_map(|key| module.get(*key).and_then(toml::Value::as_str))
                .collect();
            let passport = module.get("passport");
            texts.extend(
                passport
                    .and_then(|p| p.get("reads"))
                    .and_then(toml::Value::as_str),
            );
            if let Some(explain) = module.get("explain").and_then(toml::Value::as_table) {
                texts.extend(explain.values().filter_map(toml::Value::as_str));
            }
            let rules = module
                .get("files")
                .and_then(|f| f.get("rules.yml"))
                .and_then(toml::Value::as_str);
            texts.extend(
                rules
                    .into_iter()
                    .flat_map(str::lines)
                    .filter_map(|line| line.trim().strip_prefix("message: "))
                    // A message that only repeats a name of the code.
                    .filter(|text| !text.contains('$')),
            );
            assert!(!texts.is_empty());
            for text in texts {
                assert!(portuguese(text).is_some(), "{text}");
            }
        }
    }

    #[test]
    fn the_reasons_the_engine_builds_are_in_portuguese() {
        for (english, expected) in [
            (
                "no tool is installed; see `rustcry modules` and `rustcry modules install <name>` (gitleaks: its image is not here; osv: its data was never downloaded)",
                "nenhuma ferramenta está instalada; vê a aba Ferramentas e /install <nome> (gitleaks: falta a imagem; osv: os dados nunca foram descarregados)",
            ),
            (
                "gitleaks has not been run",
                "o gitleaks ainda não foi corrido",
            ),
            (
                "by gitleaks, on the files as they are now: known formats, in the files and archives as they are now; version history is not read",
                "pelo gitleaks, nos ficheiros como estão agora: formatos conhecidos, nos ficheiros e arquivos como estão agora; o histórico de versões não é lido",
            ),
            (
                "by osv (data from 3 days ago): files changed since osv last ran; 2 file(s) not given to it (2 larger than the size limit)",
                "pelo osv (dados de há 3 dias): os ficheiros mudaram desde a última execução do osv; 2 ficheiro(s) não lhe foram dados (2 maior do que o limite)",
            ),
            (
                "by noir: 1 file(s) here are listed and not given to tools",
                "pelo noir: 1 ficheiro(s) daqui só estão listados e não são dados às ferramentas",
            ),
            (
                "the last run of osv gave no result: the tool says it did not finish",
                "a última execução do osv não deu resultado: a ferramenta diz que não acabou",
            ),
            (
                "guessed from names: 3 of 4 files recognised",
                "pelos nomes: 3 de 4 ficheiros reconhecidos",
            ),
            (
                "2 too large; 5 entries in third-party, generated or version control folders",
                "2 grandes demais; 5 entradas em pastas de terceiros, geradas ou de histórico",
            ),
            (
                "1 file(s) need a person to read them",
                "1 ficheiro(s) têm de ser lidos por uma pessoa",
            ),
            ("the report is too large", "the report is too large"),
            (
                "no result from: gitleaks; did not finish: osv",
                "sem resultado de: gitleaks; não acabou: osv",
            ),
            (
                "you rejected the same code in a.py, which is gone; reject this one if that still holds",
                "já rejeitaste o mesmo código em a.py, que já não existe; rejeita este se ainda for assim",
            ),
            ("something new", "something new"),
        ] {
            assert_eq!(reason(english), expected);
        }
    }
}
