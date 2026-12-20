import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { EmptyState } from '@/components/ui/tabs';
import { UserDetails, UserList } from '@/components/settings/PersonnelPanel';
import { Agent, Llm, McpServer, Skill } from '@/models/project';
import { User } from '@/models/core';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

/** Пользователи: слева список (как Spaces), справа — детали выбранного.
 *  Здесь же настраивается агент пользователя (свой — сам, агента бота — админ)
 *  и включается/выключается бот. */
const ConfigUsersPage = observer(() => {
  const { t } = useTranslation();
  const [users] = useQuery(User, { autoupdate: true });
  const [agents] = useQuery(Agent, { autoupdate: true });
  const [skills] = useQuery(Skill, { autoupdate: true });
  const [connections] = useQuery(Llm, { autoupdate: true });
  const [mcpServers] = useQuery(McpServer, { autoupdate: true });
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const reload = () => {
    users.shadowLoad();
    agents.shadowLoad();
  };

  const selected = users.items.find((user) => user.id === selectedId) ?? null;
  const agent = selected
    ? (agents.items.find((a) => a.user_id === selected.id) ?? null)
    : null;

  return (
    <Page queries={[users, agents, skills, connections, mcpServers]} className="h-full">
      <div className="flex h-full overflow-hidden">
        <UserList
          users={users.items}
          selectedId={selectedId}
          onSelect={setSelectedId}
          isAdmin={me.is_admin}
          onChanged={reload}
        />
        <div className="min-w-0 flex-1 overflow-y-auto p-4 sm:p-6">
          {selected ? (
            <UserDetails
              key={selected.id}
              user={selected}
              agent={agent}
              skills={skills.items}
              connections={connections.items}
              mcpServers={mcpServers.items}
              isAdmin={me.is_admin}
              meId={me.user?.id ?? null}
              onChanged={reload}
            />
          ) : (
            <EmptyState>{t('users.selectUser')}</EmptyState>
          )}
        </div>
      </div>
    </Page>
  );
});

export default ConfigUsersPage;
