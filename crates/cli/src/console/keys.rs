//! What the keys do, in one place, so that the help says the same as the code.
//! Each line is the key, then what it does in English and in Portuguese.

type Key = (&'static str, &'static str, &'static str);

/// Keys that work everywhere.
pub const KEYS: &[Key] = &[
    (
        "← →, Tab, Shift+Tab",
        "other tab (arrows only with an empty box)",
        "outra aba (as setas só com a caixa vazia)",
    ),
    (
        "Esc",
        "back; in the box: close the menu, twice empties it",
        "voltar; na caixa: fecha o menu, duas vezes limpa",
    ),
    (
        "Ctrl-C",
        "stop the work; else empty the box; twice leaves",
        "parar; senão limpar; duas vezes sai",
    ),
    (
        "Mouse wheel",
        "scroll; hold Shift and drag to select text",
        "deslocar; para selecionar, Shift e arrastar",
    ),
    ("?", "this help", "esta ajuda"),
];

pub const SESSION: &[Key] = &[
    ("Enter", "run what is typed", "correr o que está escrito"),
    (
        "text without /",
        "is a question to the AI",
        "é uma pergunta à IA",
    ),
    (
        "Esc",
        "with an empty box, stop the AI or a check",
        "com a caixa vazia, parar a IA ou a verificação",
    ),
    (
        "/",
        "see the commands; arrows pick, Enter takes",
        "ver os comandos; setas escolhem, Enter aceita",
    ),
    ("Ctrl-J, or \\ then Enter", "a new line", "nova linha"),
    (
        "↑ ↓",
        "earlier commands; lines of the box",
        "comandos anteriores; linhas da caixa",
    ),
    ("Tab", "complete a command", "completar um comando"),
    (
        "Ctrl-W, Ctrl-U, Ctrl-K",
        "cut a word, to the start, to the end",
        "cortar palavra, até ao início, até ao fim",
    ),
    ("Ctrl-Y", "put back what was cut", "repor o que se cortou"),
    (
        "Ctrl-A, Ctrl-E",
        "start and end of the line",
        "início e fim da linha",
    ),
];

pub const FINDINGS: &[Key] = &[
    (
        "↑ ↓",
        "move; in a finding, scroll",
        "escolher; numa falha, deslocar",
    ),
    ("Enter", "open the finding", "abrir a falha"),
    (
        "a",
        "ask the AI about the finding",
        "perguntar à IA sobre a falha",
    ),
    (
        "r",
        "not a problem, or open again",
        "não é um problema, ou voltar a abrir",
    ),
    ("u", "which files use this one", "que ficheiros usam este"),
    ("f", "filter by kind", "filtrar por tipo"),
    (
        "c",
        "check the folder; in a finding, with its tool",
        "verificar a pasta; numa falha, com a ferramenta dela",
    ),
    ("Esc", "back", "voltar"),
];

pub const MAP: &[Key] = &[
    (
        "1 2 3 4",
        "routes, folders, who uses, what was seen",
        "rotas, pastas, quem usa, o que foi visto",
    ),
    ("↑ ↓", "move or scroll", "escolher ou deslocar"),
    (
        "Enter",
        "open the finding or the file",
        "abrir a falha ou o ficheiro",
    ),
    ("Esc", "back", "voltar"),
];

pub const TOOLS: &[Key] = &[
    ("↑ ↓", "move", "escolher"),
    ("Enter", "all about a tool", "tudo sobre a ferramenta"),
    ("i", "install it (asks first)", "instalar (pergunta antes)"),
    ("c", "check with it", "verificar com ela"),
    ("Esc", "back", "voltar"),
];

pub const NOTEBOOK: &[Key] = &[
    ("↑ ↓", "move", "escolher"),
    (
        "n t q g",
        "new note, task, question, goal",
        "nova nota, tarefa, pergunta, objetivo",
    ),
    (
        "Enter",
        "close what was dealt with (asks first)",
        "fechar o que está tratado (pergunta antes)",
    ),
    (
        "a x",
        "approve or reject a decision",
        "aprovar ou rejeitar uma decisão",
    ),
    ("Esc", "back", "voltar"),
];
