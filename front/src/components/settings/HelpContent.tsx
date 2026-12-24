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
      'Команда — её члены, ролей внутри команды нет: создаёт команду и ведёт её ' +
      'состав глобальный админ, каждое изменение состава остаётся в истории. ' +
      'У проекта одна команда, команда ведёт много проектов; открывают сессии и ' +
      'пишут в чатах проекта только её члены. Агент привязывается к пользователю ' +
      'и отвечает на сообщения для него. Бот — пользователь без входа, его ' +
      'заводит админ прямо в aga и настраивает на нём агента; человек настраивает ' +
      'агента на себе и включает его, пока сам недоступен. Агент наследует права ' +
      'своего пользователя и сверх них имеет свои: правила, скиллы (по имени из ' +
      'каталога), инструменты, MCP-серверы и подключение к LLM. Деактивированный ' +
      'пользователь читает, но никуда не пишет, — молчит и его агент.',
    configTitle: 'Из чего состоит конфиг',
    configIntro: 'Раздел Config веб-клиента состоит из таких частей:',
    sections: [
      {
        name: 'Projects',
        text: 'проекты: имя и команда; git-репозиторий проекта хранит ядро — заводит его админ, станции клонируют и пушат туда; внешний репозиторий (адрес и ключ, отправка и подтягивание) ведёт админ, ключ не показывается; опубликованные приложения — ссылки, которые открывает любой без входа; публикует и снимает их агент-админ по просьбе в чате проекта',
      },
      {
        name: 'Users',
        text: 'пользователи и их агенты: локальные учётки (логин/пароль в aga), люди из опционального SSO (Keycloak) и боты; админ заводит людей и ботов, активирует и деактивирует любого; агент привязан к пользователю (один на пользователя): своего настраивает сам пользователь, агента бота — админ, выключить любого агента может админ, удаления нет',
      },
      {
        name: 'Skills',
        text: 'каталог скиллов: у записи одно текущее содержимое, правки пишутся в историю',
      },
      {
        name: 'Teams',
        text: 'команды: члены, проекты команды и история состава; создаёт команды и ведёт состав глобальный админ',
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
      'A team is its members, with no roles inside: the global admin creates a ' +
      'team and manages its members, every change stays in the team history. ' +
      'A project has one team, a team runs many projects; only its members open ' +
      'sessions and write in project chats. An agent is bound to a user and ' +
      'answers messages for them. A bot is a user without a login: the admin ' +
      'creates it right in aga and configures its agent; a person configures an ' +
      'agent on themselves and turns it on while they are away. The agent ' +
      'inherits its user\'s rights and has its own on top: rules, skills (by ' +
      'name from the catalog), tools, MCP servers and an LLM connection. A ' +
      'deactivated user reads but writes nowhere, and so does their agent.',
    configTitle: 'What the config consists of',
    configIntro: 'The Config section of the web client has these parts:',
    sections: [
      {
        name: 'Projects',
        text: 'projects: name and team; the core keeps the project git repository — the admin creates it, stations clone and push there; the external repository (address and key, sending and pulling) is run by the admin, the key is never shown; published apps are links anyone can open without logging in — the admin agent publishes and unpublishes them when asked in the project chat',
      },
      {
        name: 'Users',
        text: 'users and their agents: local accounts (login/password in aga), people from optional SSO (Keycloak) and bots; the admin creates people and bots, activates and deactivates anyone; an agent is bound to a user (one per user): a person configures their own agent, the admin configures bots\' agents and can turn any agent off, there is no deleting',
      },
      {
        name: 'Skills',
        text: 'the skills catalog: a record has one current content, edits are written to history',
      },
      {
        name: 'Teams',
        text: 'teams: members, the team projects and the membership history; the global admin creates teams and manages members',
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