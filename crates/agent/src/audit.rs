//! The kinds of investigation a person can ask for. Each one is a question of
//! its own to the AI, so that it works in a different way for each.

/// What an investigation looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// Everything that can be.
    All,
    /// Who may see and change what.
    Access,
    /// What reaches the database, commands and files.
    Data,
    /// Secrets in files and libraries with known flaws.
    Secrets,
    /// What was found before, after the person changed the code.
    Again,
    /// What the program answers and to whom.
    Exposed,
}

/// Every focus, in the order it is offered.
pub const FOCUSES: [Focus; 6] = [
    Focus::All,
    Focus::Access,
    Focus::Data,
    Focus::Secrets,
    Focus::Exposed,
    Focus::Again,
];

impl Focus {
    /// The word it is asked for with.
    pub fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Access => "access",
            Self::Data => "data",
            Self::Secrets => "secrets",
            Self::Exposed => "exposed",
            Self::Again => "again",
        }
    }

    /// The focus of a word, or of its number in the list.
    pub fn from_name(name: &str) -> Option<Self> {
        let numbered = name
            .parse::<usize>()
            .ok()
            .and_then(|n| FOCUSES.get(n.checked_sub(1)?).copied());
        numbered.or_else(|| FOCUSES.into_iter().find(|f| f.name() == name))
    }

    /// What it looks at, for a person: in English and in Portuguese.
    pub fn title(self) -> (&'static str, &'static str) {
        match self {
            Self::All => ("everything", "tudo"),
            Self::Access => (
                "who may see and change what",
                "quem pode ver e mexer no quê",
            ),
            Self::Data => (
                "database, commands and files",
                "base de dados, comandos e ficheiros",
            ),
            Self::Secrets => ("secrets and libraries", "segredos e bibliotecas"),
            Self::Exposed => (
                "what the program answers to anyone",
                "o que o programa responde a qualquer um",
            ),
            Self::Again => (
                "what changed, to see what is still there",
                "o que mudou, para ver o que continua lá",
            ),
        }
    }

    /// The question put to the AI, in English or else in Portuguese.
    pub fn question(self, english: bool) -> String {
        let (en, pt) = self.title();
        let task = match self {
            Self::All => (
                "Look for every kind of flaw: who may see and change what, what reaches the \
                 database, commands, files and pages, secrets, and libraries with known flaws.",
                "Procura todos os tipos de falha: quem pode ver e mexer no quê, o que chega à base \
                 de dados, a comandos, a ficheiros e a páginas, segredos e bibliotecas com falhas \
                 conhecidas.",
            ),
            Self::Access => (
                "For each address the program answers, check that it asks who is calling and \
                 that each user only reaches their own data and what their role allows. Compare \
                 the routes with each other: the one that differs is often the flaw.",
                "Para cada endereço a que o programa responde, confirma que pergunta quem está a \
                 pedir e que cada um só chega aos seus dados e ao que o seu papel permite. \
                 Compara as rotas entre si: a que é diferente costuma ser a falha.",
            ),
            Self::Data => (
                "Follow what comes from a request to database queries, system commands, file \
                 paths, pages and addresses the server calls, and report where it arrives \
                 without being checked.",
                "Segue o que vem de um pedido até consultas à base de dados, comandos do sistema, \
                 caminhos de ficheiros, páginas e endereços que o servidor chama, e aponta onde \
                 chega sem ser verificado.",
            ),
            Self::Secrets => (
                "Run the checks for secrets and libraries. For each library with a known flaw, \
                 look whether the project uses the part that is affected. Look at how passwords \
                 and keys are kept.",
                "Corre as verificações de segredos e de bibliotecas. Para cada biblioteca com \
                 falha conhecida, vê se o projeto usa a parte afetada. Vê como se guardam \
                 palavras-passe e chaves.",
            ),
            Self::Exposed => (
                "List what the program answers without asking who is calling, and say for each \
                 whether that is a problem.",
                "Vê o que o programa responde sem perguntar quem está a pedir, e diz de cada um \
                 se isso é um problema.",
            ),
            Self::Again => (
                "The code changed. Run the tools again. Then, for each suspicion marked to be \
                 confirmed, read its file as it is now and use assess: holds if the flaw is still \
                 there, does_not_hold if it is gone. Where it is still there but moved, say the new \
                 line. Then say which are gone, which remain, and anything new in what changed.",
                "O código mudou. Volta a correr as ferramentas. Depois, para cada suspeita marcada \
                 como por confirmar, lê o ficheiro como está agora e usa assess: holds se a falha \
                 continua lá, does_not_hold se desapareceu. Se continua mas mudou de sítio, diz a \
                 linha nova. No fim diz quais desapareceram, quais continuam, e o que houver de novo \
                 no que mudou.",
            ),
        };
        if english {
            format!(
                "Investigation: {en}. {} Run the tools you need, read the code, assess the \
                 findings of the tools you look into, keep what you suspect as you find it, and \
                 end with what matters most and what you did not look at.",
                task.0
            )
        } else {
            format!(
                "Investigação: {pt}. {} Corre as ferramentas de que precisares, lê o código, dá a \
                 tua leitura das falhas das ferramentas que vires, guarda as suspeitas à medida \
                 que as achas, e termina com o que mais importa e o que não viste.",
                task.1
            )
        }
    }
}
