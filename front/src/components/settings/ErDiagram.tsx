import type { HelpLang } from './TeamDiagram';

interface ErLabels {
  title: string;
  team: string;
  teamAttrs: string[];
  members: string;
  user: string;
  userAttrs: string[];
  runs: string;
  project: string;
  projectAttrs: string[];
  boundTo: string;
  agent: string;
  agentAttrs: string[];
  skill: string;
  skillAttrs: string[];
  skillsBy: string;
  llm: string;
  llmAttrs: string[];
  llmChoice: string;
  mcp: string;
  mcpAttrs: string[];
  mcpBy: string;
}

const LABELS: Record<HelpLang, ErLabels> = {
  ru: {
    title: 'ERP: связи сущностей конфига',
    team: 'Team',
    teamAttrs: ['название', 'члены без ролей', 'история состава'],
    members: 'члены команды',
    user: 'User',
    userAttrs: ['локальная учётка, человек из SSO (опционально) или бот aga', 'активен / деактивирован'],
    runs: 'ведёт проекты',
    project: 'Project',
    projectAttrs: ['имя', 'одна команда', 'git в ядре (заводит админ)', 'внешний репозиторий'],
    boundTo: 'привязан к пользователю, отвечает за него',
    agent: 'Agent',
    agentAttrs: ['правила', 'инструменты', 'включён / выключен'],
    skill: 'Skill',
    skillAttrs: ['название', 'содержимое'],
    skillsBy: 'выдаётся по имени из каталога',
    llm: 'LLM',
    llmAttrs: ['название', 'url, ключ, модель', 'одно — дефолтная'],
    llmChoice: 'выбор подключения; без выбора — дефолтная',
    mcp: 'MCP',
    mcpAttrs: ['название', 'http (url) или stdio (команда)'],
    mcpBy: 'инструменты серверов по имени',
  },
  en: {
    title: 'ERP: config entity relationships',
    team: 'Team',
    teamAttrs: ['name', 'members without roles', 'membership history'],
    members: 'team members',
    user: 'User',
    userAttrs: ['local account, optional SSO user or an aga bot', 'active / deactivated'],
    runs: 'runs projects',
    project: 'Project',
    projectAttrs: ['name', 'one team', 'git in core (created by the admin)', 'external repository'],
    boundTo: 'bound to a user, answers for them',
    agent: 'Agent',
    agentAttrs: ['rules', 'tools', 'on / off'],
    skill: 'Skill',
    skillAttrs: ['name', 'content'],
    skillsBy: 'given by name from the catalog',
    llm: 'LLM',
    llmAttrs: ['name', 'url, key, model', 'one is default'],
    llmChoice: 'picks a connection; without one — default LLM',
    mcp: 'MCP',
    mcpAttrs: ['name', 'http (url) or stdio (command)'],
    mcpBy: 'server tools by name',
  },
};

function EntityBox({ name, attrs }: { name: string; attrs: string[] }) {
  return (
    <div className="w-44 rounded-lg border-2 border-input bg-background p-2.5 text-xs shadow-sm">
      <div className="mb-1 border-b border-border pb-1 text-center font-semibold text-foreground">
        {name}
      </div>
      <ul className="space-y-0.5 text-muted-foreground">
        {attrs.map((a) => (
          <li key={a}>{a}</li>
        ))}
      </ul>
    </div>
  );
}

function RelationColumn({ label, box }: { label: string; box: React.ReactNode }) {
  return (
    <div className="flex w-44 flex-col items-center">
      <div className="h-4 w-px bg-border" />
      <span className="text-center text-[10px] text-muted-foreground">{label}</span>
      <div className="h-4 w-px bg-border" />
      {box}
    </div>
  );
}

function Link({ label }: { label: string }) {
  return (
    <div className="flex flex-col items-center">
      <div className="h-3 w-px bg-border" />
      <span className="text-center text-[10px] text-muted-foreground">{label}</span>
      <div className="h-3 w-px bg-border" />
    </div>
  );
}

// ERP-диаграмма связей сущностей конфига: HTML-разметка, как и диаграмма
// состава команды (без библиотек диаграмм). Статическая схема, не данные.
export const ErDiagram = ({ lang }: { lang: HelpLang }) => {
  const t = LABELS[lang];
  return (
    <div
      data-testid="er-diagram"
      className="mt-4 overflow-x-auto rounded-xl border border-border bg-muted/40 p-4"
    >
      <div className="mb-5 text-center text-xs font-medium text-muted-foreground">{t.title}</div>
      <div className="flex flex-col items-center">
        <div className="flex items-start justify-center gap-8">
          <div className="flex flex-col items-center">
            <EntityBox name={t.team} attrs={t.teamAttrs} />
            <Link label={t.members} />
            <EntityBox name={t.user} attrs={t.userAttrs} />
            <Link label={t.boundTo} />
            <EntityBox name={t.agent} attrs={t.agentAttrs} />
          </div>
          <div className="flex flex-col items-center">
            <div className="h-10" />
            <Link label={t.runs} />
            <EntityBox name={t.project} attrs={t.projectAttrs} />
          </div>
        </div>
        <div className="mt-3 w-full">
          <div className="flex justify-around border-t border-input pt-4">
            <RelationColumn
              label={t.skillsBy}
              box={<EntityBox name={t.skill} attrs={t.skillAttrs} />}
            />
            <RelationColumn
              label={t.llmChoice}
              box={<EntityBox name={t.llm} attrs={t.llmAttrs} />}
            />
            <RelationColumn
              label={t.mcpBy}
              box={<EntityBox name={t.mcp} attrs={t.mcpAttrs} />}
            />
          </div>
        </div>
      </div>
    </div>
  );
};
