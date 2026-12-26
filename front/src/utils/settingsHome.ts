import me from '@/services/me';

/** С чего открываются настройки: админу — станции, участнику — проекты. */
export const settingsHome = () => (me.is_admin ? '/spaces' : '/config/projects');
