import { lazy, Suspense } from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { Loading } from './components/core/Loading';
import './index.css';
import './i18n/config';
import { settingsHome } from './utils/settingsHome';
import { theme } from './utils/theme';

const AppLayout = lazy(() => import('./pages/app/layout'));
const ProjectsPage = lazy(() => import('./pages/app/projects'));
const TeamsPage = lazy(() => import('./pages/app/teams'));
const ConfigCapabilitiesPage = lazy(() => import('./pages/app/configCapabilities'));
const ConfigUsersPage = lazy(() => import('./pages/app/configUsers'));
const ConfigLlmPage = lazy(() => import('./pages/app/configLlm'));
const ConfigMcpPage = lazy(() => import('./pages/app/configMcp'));
const ConfigHelpPage = lazy(() => import('./pages/app/configHelp'));
const CapabilityHistoryPage = lazy(() => import('./pages/app/capabilityHistory'));
const WorkstationsPage = lazy(() => import('./pages/app/workstations'));
const PlansPage = lazy(() => import('./pages/app/plans'));
const FilesPage = lazy(() => import('./pages/app/files'));
const ChangesPage = lazy(() => import('./pages/app/changes'));
const ChatPage = lazy(() => import('./pages/app/chat'));
const ProfilePage = lazy(() => import('./pages/app/profile'));

/** Рисуется внутри AppLayout, когда вход уже проверен и роль известна. */
const SettingsHome = () => <Navigate to={settingsHome()} replace />;

theme.init();

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <BrowserRouter>
      <Routes>
        <Route
          path="/"
          element={
            <Suspense fallback={<Loading />}>
              <AppLayout />
            </Suspense>
          }
        >
          <Route index element={<Navigate to="/chat" replace />} />
          <Route path="config/projects/:id?/:tab?" element={<ProjectsPage />} />
          <Route path="config/env" element={<Navigate to="/config/projects" replace />} />
          <Route path="config/users/:id?" element={<ConfigUsersPage />} />
          <Route path="config/skills/:id?" element={<ConfigCapabilitiesPage />} />
          <Route path="config/shortcuts/:id?" element={<ConfigCapabilitiesPage />} />
          <Route path="config/teams/:id?" element={<TeamsPage />} />
          <Route path="config/agents" element={<Navigate to="/config/users" replace />} />
          <Route path="config/llms" element={<ConfigLlmPage />} />
          <Route path="config/mcp" element={<ConfigMcpPage />} />
          <Route path="config/help" element={<ConfigHelpPage />} />
          <Route path="skills/:id/history" element={<CapabilityHistoryPage />} />
          <Route path="shortcuts/:id/history" element={<CapabilityHistoryPage />} />
          <Route path="spaces/:id?" element={<WorkstationsPage />} />
          <Route path="config/spaces" element={<Navigate to="/spaces" replace />} />
          <Route path="workstations" element={<Navigate to="/spaces" replace />} />
          <Route path="plans" element={<PlansPage />} />
          <Route path="files" element={<FilesPage />} />
          <Route path="spaces/:id/changes" element={<ChangesPage />} />
          <Route path="workstations/:id/changes" element={<ChangesPage />} />
          <Route path="chat" element={<ChatPage />} />
          <Route path="chat/:id" element={<ChatPage />} />
          <Route path="profile" element={<ProfilePage />} />
          <Route path="settings" element={<SettingsHome />} />
          <Route path="projects" element={<Navigate to="/config/projects" replace />} />
          <Route path="capabilities" element={<Navigate to="/config/skills" replace />} />
          <Route path="sessions" element={<Navigate to="/chat" replace />} />
          <Route path="*" element={<Navigate to="/chat" replace />} />
        </Route>
      </Routes>
    </BrowserRouter>,
);