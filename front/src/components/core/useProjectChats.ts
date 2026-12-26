import { useEffect } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Chat, isPrivate, openPrivateChat, openSession } from '@/models/chat';
import pub_sub from '@/services/pub-sub';
import { useApp } from '@/store-hooks';
import { useQuery } from '@/utils/mobx';
import { throttle } from '@/utils/throttle';
import { useAction } from '@/utils/useAction';

/** Чаты выбранного проекта для сайдбара и, у админа, закрытые чаты — они вне
 *  проектов и видны при любом выбранном. Проект живёт в адресе (`?project=`):
 *  в режиме чатов он всегда выбран и следует за открытым чатом. */
export function useProjectChats(chatMode: boolean) {
  const { activeProject } = useApp();
  const location = useLocation();
  const navigate = useNavigate();
  const [chats] = useQuery(Chat, { autoupdate: true });
  const { act, busy: creating } = useAction();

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

  // Проект в режиме чатов всегда выбран: если в URL его нет — берём первый.
  useEffect(() => {
    if (!chatMode || !hasProjects) return;
    if (activeProject.value == null) {
      activeProject.set(projects[0].id);
    }
  }, [chatMode, hasProjects, activeProject.value, projects, activeProject]);

  const selectedProjectId = activeProject.value == null ? null : Number(activeProject.value);
  const selectedProject = projects.find((p) => p.id === selectedProjectId);
  const chatMatch = location.pathname.match(/^\/chat\/(\d+)/);
  const currentChatId = chatMatch ? Number(chatMatch[1]) : null;
  const visibleChats = chats.items.filter(
    (c) => isPrivate(c) || c.project_id === selectedProjectId,
  );

  // Ушли из чата — его отметка «прочитано» уже в ядре: перечитать список.
  useEffect(() => {
    if (currentChatId !== null) return () => void chats.load();
  }, [chats, currentChatId]);

  // Открыт чат другого проекта (ссылка, закладка) — показать список его
  // проекта. Дальше выбор за человеком: сменил проект — чат остаётся открытым.
  const openChatProject = chats.items.find((c) => c.id === currentChatId)?.project_id || null;
  useEffect(() => {
    if (openChatProject === null || !hasProjects) return;
    if (Number(activeProject.value) !== openChatProject) activeProject.set(openChatProject);
  }, [currentChatId, openChatProject, hasProjects, activeProject]);

  const create = async (open: () => Promise<Chat>) => {
    if (creating) return;
    await act(
      async () => {
        const chat = await open();
        void chats.load();
        navigate({ pathname: `/chat/${chat.id}`, search: location.search });
      },
      null,
      'sessions.failedToOpen',
    );
  };
  const createChat = async () => {
    if (!selectedProject || selectedProject.frozen) return;
    await create(() => openSession(selectedProject.id));
  };
  const createPrivateChat = () => create(openPrivateChat);

  return {
    chats: visibleChats,
    currentChatId,
    activeProject,
    hasProjects,
    frozen: selectedProject?.frozen ?? false,
    canCreate: !!selectedProject && !selectedProject.frozen && !creating,
    createChat,
    createPrivateChat,
  };
}
