// Языки справки. Пока два: русский (по умолчанию) и английский.
export type HelpLang = 'ru' | 'en';

interface DiagramLabels {
  team: string;
  people: string;
  agentUsers: string;
  role: Record<'admin' | 'member', string>;
  projects: string;
  agent: string;
  standIn: string;
  off: string;
  skills: string;
  tools: string;
  llm: string;
  defaultLlm: string;
}

const LABELS: Record<HelpLang, DiagramLabels> = {
  ru: {
    team: 'Команда',
    people: 'люди',
    agentUsers: 'пользователи агентов (без пароля)',
    role: { admin: 'админ', member: 'участник' },
    projects: 'Проекты команды',
    agent: 'агент',
    standIn: 'замена, пока человека нет',
    off: 'выключен',
    skills: 'Скиллы',
    tools: 'Инструменты',
    llm: 'LLM',
    defaultLlm: 'дефолтная',
  },
  en: {
    team: 'Team',
    people: 'people',
    agentUsers: 'agent users (no password)',
    role: { admin: 'admin', member: 'member' },
    projects: 'Team projects',
    agent: 'agent',
    standIn: 'stands in while the person is away',
    off: 'off',
    skills: 'Skills',
    tools: 'Tools',
    llm: 'LLM',
    defaultLlm: 'default',
  },
};

interface MemberNode {
  name: string;
  role: 'admin' | 'member';
  /** Агент, привязанный к пользователю (если есть). */
  agent?: {
    skills: string[];
    tools: string[];
    /** Имя подключения к LLM или 'default' — дефолтная LLM со страницы «LLM». */
    llm: string;
    standIn?: boolean;
  };
}

// Пример команды: люди и пользователи агентов с ролями. Статическая схема
// состава, а не реальные данные платформы.
const PEOPLE: MemberNode[] = [
  {
    name: 'alice',
    role: 'admin',
    agent: { skills: [], tools: ['cat', 'grep'], llm: 'default', standIn: true },
  },
  { name: 'bob', role: 'member' },
];
const AGENT_USERS: MemberNode[] = [
  {
    name: 'coder',
    role: 'member',
    agent: { skills: ['git-workflow'], tools: ['git', 'make'], llm: 'ollama-local' },
  },
  {
    name: 'reviewer',
    role: 'member',
    agent: { skills: ['review'], tools: ['git', 'grep'], llm: 'default' },
  },
];
const PROJECTS = ['backend.git', 'mobile.git'];

function MemberBox({ node, labels }: { node: MemberNode; labels: DiagramLabels }) {
  return (
    <div className="w-48 rounded-lg border border-input bg-background p-2.5 text-xs shadow-sm">
      <div className="mb-1 font-semibold text-foreground">
        @{node.name} · {labels.role[node.role]}
      </div>
      {node.agent && (
        <div className="space-y-0.5 border-t border-border pt-1 text-muted-foreground">
          <div className="font-medium text-foreground">
            {labels.agent}
            {node.agent.standIn && ` — ${labels.standIn}, ${labels.off}`}
          </div>
          <div>
            {labels.skills}: {node.agent.skills.join(', ') || '—'}
          </div>
          <div>
            {labels.tools}: {node.agent.tools.join(', ')}
          </div>
          <div>
            {labels.llm}: {node.agent.llm === 'default' ? labels.defaultLlm : node.agent.llm}
          </div>
        </div>
      )}
    </div>
  );
}

function Group({ title, nodes, labels }: { title: string; nodes: MemberNode[]; labels: DiagramLabels }) {
  return (
    <div className="flex flex-col items-center gap-2">
      <div className="text-[10px] text-muted-foreground">{title}</div>
      <div className="flex flex-wrap justify-center gap-3">
        {nodes.map((n) => (
          <MemberBox key={n.name} node={n} labels={labels} />
        ))}
      </div>
    </div>
  );
}

// Диаграмма состава команды: члены с ролями (люди и пользователи агентов),
// агенты у пользователей, проекты команды. HTML-разметка без библиотек.
export const TeamDiagram = ({ lang }: { lang: HelpLang }) => {
  const labels = LABELS[lang];
  return (
    <div
      data-testid="team-diagram"
      className="mt-4 overflow-x-auto rounded-xl border border-border bg-muted/40 p-4"
    >
      <div className="mb-5 rounded-lg border border-primary/20 bg-primary/5 px-3 py-2 text-center">
        <div className="text-sm font-semibold text-foreground">Team</div>
        <div className="text-xs text-muted-foreground">{labels.team}</div>
      </div>
      <div className="flex flex-col items-center gap-4 lg:flex-row lg:items-start lg:justify-center">
        <Group title={labels.people} nodes={PEOPLE} labels={labels} />
        <Group title={labels.agentUsers} nodes={AGENT_USERS} labels={labels} />
      </div>
      <div className="mt-4 border-t border-input pt-3 text-center text-xs text-muted-foreground">
        <span className="font-medium text-foreground">{labels.projects}:</span> {PROJECTS.join(', ')}
      </div>
    </div>
  );
};
