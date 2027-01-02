import { useEffect } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Chat, chatApi, openSession } from '@/models/chat';
import pub_sub from '@/services/pub-sub';
import { lastProject } from '@/models/project';
import { useApp } from '@/store-hooks';
import { useQuery } from '@/utils/mobx';
import { throttle } from '@/utils/throttle';
import { useAction } from '@/utils/useAction';

/** Чаты выбранного проекта для сайдбара. Проект живёт в адресе (`?project=`): в
 *  режиме чатов он всегда выбран и следует за открытым чатом. Проект настроек
 *  первым выбирает только сам админ. */
export function useProjectChats(chatMode: boolean) {
  const { activeProject } = useApp();
  const location = useLocation();
  const navigate = useNavigate();
  const [chats] = useQuery(Chat, { autoupdate: true });
  const { act, busy: creating } = useAction();
  const { act: actOnList } = useAction(() => void chats.load());

  // Список чатов обновляется по websocket: новое сообщение (в том числе из
  // другого процесса-агента) перезагружает список без опроса.
  useEffect(() => {
    const reload = throttle(() => void chats.load(), 1000);
    const unsubscribe = pub_sub.on_event(() => reload());
    return () => {
      reload.cancel();
      unsubscribe();
    };
  }, [chats]);

  const projects = activeProject.options.items;
  const hasProjects = projects.length > 0;

  // Проект в режиме чатов всегда выбран: если в URL его нет — берём последний.
  const lastId = lastProject(projects)?.id;
  useEffect(() => {
    if (!chatMode || lastId === undefined) return;
    if (activeProject.value == null) activeProject.set(lastId);
  }, [chatMode, lastId, activeProject.value, activeProject]);

  const selectedProjectId = activeProject.value == null ? null : Number(activeProject.value);
  const selectedProject = projects.find((p) => p.id === selectedProjectId);
  const chatMatch = location.pathname.match(/^\/chat\/(\d+)/);
  const currentChatId = chatMatch ? Number(chatMatch[1]) : null;
  const visibleChats = chats.items.filter((c) => c.project_id === selectedProjectId);

  // Ушли из чата — его отметка «прочитано» уже в ядре: перечитать список.
  useEffect(() => {
    if (currentChatId !== null) return () => void chats.load();
  }, [chats, currentChatId]);

  // Открыт чат другого проекта (ссылка, закладка) — показать список его
  // проекта. Дальше выбор за человеком: сменил проект — чат остаётся открытым.
  // Чужого чата в списке нет, он — среди загруженных.
  const openChat = currentChatId === null ? undefined : Chat.getModelDescriptor().cache.get(currentChatId);
  const openChatProject = (openChat as Chat | undefined)?.project_id || null;
  useEffect(() => {
    if (openChatProject === null || !hasProjects) return;
    if (Number(activeProject.value) !== openChatProject) activeProject.set(openChatProject);
  }, [currentChatId, openChatProject, hasProjects, activeProject]);

  const createChat = async () => {
    if (creating || !selectedProject || selectedProject.frozen) return;
    await act(
      async () => {
        const chat = await openSession(selectedProject.id);
        void chats.load();
        navigate({ pathname: `/chat/${chat.id}`, search: location.search });
      },
      null,
      'sessions.failedToOpen',
    );
  };

  // Закрепление видно только самому человеку: события о нём нет.
  const pinChat = (chat: Chat) =>
    actOnList(() => chatApi.pin(chat.id, !chat.pinned), null, 'chat.pinFailed');

  return {
    chats: visibleChats,
    currentChatId,
    activeProject,
    hasProjects,
    frozen: selectedProject?.frozen ?? false,
    canCreate: !!selectedProject && !selectedProject.frozen && !creating,
    createChat,
    pinChat,
  };
}
