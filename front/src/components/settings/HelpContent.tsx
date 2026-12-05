import { TeamDiagram, type HelpLang } from './TeamDiagram';
import { ErDiagram } from './ErDiagram';

// Статическая справка: текст одинаков при любой настройке платформы, к данным
// не ходит. Поддерживать актуальность — вручную, при изменении состава конфига.
const CONTENT: Record<
  HelpLang,
  {
    teamTitle: string;
    teamIntro: string;
    configTitle: string;
    configIntro: string;
    sections: Array<{ name: string; text: string }>;
  }
> = {
  ru: {
    teamTitle: 'Команда и агенты',
    teamIntro:
      'Команда — пользователи с ролями: админ меняет состав и роли, участник ' +
      'работает в проектах команды. У проекта одна команда, команда ведёт много ' +
      'проектов; открывают сессии и пишут в чатах проекта только её члены. ' +
      'Агент привязывается к пользователю и отвечает на сообщения для него — ' +
      'обычно под агента заводят отдельного пользователя без пароля, а агента ' +
      'человека включают вместо него, пока тот недоступен. Агент наследует права ' +
      'своего пользователя и сверх них имеет свои: правила, скиллы (по имени из ' +
      'каталога), инструменты, MCP-серверы и подключение к LLM.',
    configTitle: 'Из чего состоит конфиг',
    configIntro: 'Раздел Config веб-клиента состоит из таких частей:',
    sections: [
      {
        name: 'Env',
        text: 'публичный SSH-ключ aga: доступ воркстейшнов к git-репозиториям проекта; ключ задаёт админ в окружении ядра',
      },
      {
        name: 'Users',
        text: 'персонал: пользователи приходят из SSO (Keycloak), в том числе учётки агентов, ни разу не входившие; внутри aga учётки не редактируются',
      },
      {
        name: 'Skills',
        text: 'каталог скиллов: у записи одно текущее содержимое, правки пишутся в историю',
      },
      {
        name: 'Teams',
        text: 'команды: состав с ролями и проекты команды; создать команду может любой участник',
      },
      {
        name: 'Agents',
        text: 'агенты: к какому пользователю привязан, включён ли и его настройки; привязывает и настраивает админ, включает и выключает ещё и сам пользователь',
      },
      {
        name: 'LLM',
        text: 'подключения к LLM: название, url, ключ и модель; у агента выбирается подключение, одно из подключений — дефолтная LLM',
      },
    ],
  },
  en: {
    teamTitle: 'Teams and agents',
    teamIntro:
      'A team is a set of users with roles: an admin changes members and roles, ' +
      'a member works in the team projects. A project has one team, a team runs ' +
      'many projects; only its members open sessions and write in project chats. ' +
      'An agent is bound to a user and answers messages for them — usually a ' +
      'dedicated user without a password is created for the agent, and a ' +
      'person\'s agent is turned on to stand in while they are away. The agent ' +
      'inherits its user\'s rights and has its own on top: rules, skills (by ' +
      'name from the catalog), tools, MCP servers and an LLM connection.',
    configTitle: 'What the config consists of',
    configIntro: 'The Config section of the web client has these parts:',
    sections: [
      {
        name: 'Env',
        text: 'the public aga SSH key: workstation access to project git repositories; set by the admin in the core environment',
      },
      {
        name: 'Users',
        text: 'the personnel: users come from SSO (Keycloak), including agent accounts that never logged in; accounts are not edited inside aga',
      },
      {
        name: 'Skills',
        text: 'the skills catalog: a record has one current content, edits are written to history',
      },
      {
        name: 'Teams',
        text: 'teams: members with roles and the team projects; any member can create a team',
      },
      {
        name: 'Agents',
        text: 'agents: which user an agent is bound to, whether it is on, and its settings; the admin binds and configures, the user can also turn it on and off',
      },
      {
        name: 'LLM',
        text: 'LLM connections: name, url, key and model; each agent picks a connection, one connection is the default LLM',
      },
    ],
  },
};

export const HelpContent = ({ lang }: { lang: HelpLang }) => {
  const t = CONTENT[lang];
  return (
    <div className="space-y-8">
      <section>
        <h2 className="text-base font-semibold text-foreground">{t.teamTitle}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t.teamIntro}</p>
        <TeamDiagram lang={lang} />
      </section>
      <section>
        <h2 className="text-base font-semibold text-foreground">{t.configTitle}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t.configIntro}</p>
        <ul className="mt-3 space-y-2">
          {t.sections.map((s) => (
            <li key={s.name} className="text-sm text-muted-foreground">
              <span className="font-medium text-foreground">{s.name}</span> — {s.text}
            </li>
          ))}
        </ul>
        <ErDiagram lang={lang} />
      </section>
    </div>
  );
};