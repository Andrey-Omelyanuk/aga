{{/* Имена хостов. */}}
{{- define "aga.domain" -}}
{{- required "Задайте domain — домен aga, например: --set domain=aga.example.com (infra/INSTALL.md)" .Values.domain -}}
{{- end -}}
{{- define "aga.host.web" -}}{{ .Values.hosts.web | default (include "aga.domain" .) }}{{- end -}}
{{- define "aga.host.api" -}}{{ .Values.hosts.api | default (printf "api.%s" (include "aga.domain" .)) }}{{- end -}}
{{- define "aga.host.pubsub" -}}{{ .Values.hosts.pubsub | default (printf "pub-sub.%s" (include "aga.domain" .)) }}{{- end -}}

{{/* Адреса, как их видит браузер. CORS ядра и Origin Centrifugo сравнивают их
строкой, поэтому собираются они только здесь. */}}
{{- define "aga.port" -}}{{ with .Values.port }}:{{ . }}{{ end }}{{- end -}}
{{- define "aga.url.web" -}}{{ .Values.scheme }}://{{ include "aga.host.web" . }}{{ include "aga.port" . }}{{- end -}}
{{- define "aga.url.api" -}}{{ .Values.scheme }}://{{ include "aga.host.api" . }}{{ include "aga.port" . }}{{- end -}}
{{- define "aga.url.pubsub" -}}
{{ ternary "wss" "ws" (eq .Values.scheme "https") }}://{{ include "aga.host.pubsub" . }}{{ include "aga.port" . }}/connection/websocket
{{- end -}}

{{/* Хост зоны публикаций. Внутри зоны — только приложения, aga в ней не открылась бы. */}}
{{- define "aga.host.apps" -}}
{{- $host := (urlParse .Values.apps.url).host | splitList ":" | first -}}
{{- if not $host }}{{ fail (printf "apps.url=%s: нужен адрес, например https://apps.example.com" .Values.apps.url) }}{{ end -}}
{{- range list (include "aga.host.web" .) (include "aga.host.api" .) (include "aga.host.pubsub" .) -}}
{{- if hasSuffix (printf ".%s" $host) (printf ".%s" .) }}{{ fail (printf "apps.url: %s — внутри зоны публикаций %s, aga по нему не откроется. Домен публикаций должен быть отдельным" . $host) }}{{ end -}}
{{- end -}}
{{- $host -}}
{{- end -}}

{{/* Образ aga: dict "root" $ "name" "core". */}}
{{- define "aga.image" -}}
{{- get .root.Values.images .name | required (printf "images.%s: образы aga собирает и подставляет make install (infra/INSTALL.md)" .name) -}}
{{- end -}}

{{- define "aga.secretName" -}}{{ .Values.secrets.existingSecret | default "aga-secrets" }}{{- end -}}
{{/* Переменная из Secret'а: dict "root" $ "name" "…" "key" "…". */}}
{{- define "aga.secretEnv" -}}
- name: {{ .name }}
  valueFrom:
    secretKeyRef:
      name: {{ include "aga.secretName" .root }}
      key: {{ .key }}
{{- end -}}

{{/* Смена конфига или секретов пересоздаёт поды: читаются они при старте. */}}
{{- define "aga.configHash" -}}
{{ printf "%s %s %s" (include "aga.config" .) .Values.sso.clientSecret .Values.secrets.checksum | sha256sum | trunc 16 }}
{{- end -}}

{{/* Конфиг ядра и рантайма. Секретов в нём нет — они в env (aga.env). */}}
{{- define "aga.config" -}}
{{- if not (or .Values.auth.local .Values.sso.enabled) }}{{ fail "auth.local и sso.enabled выключены оба: aga открылась бы всем без входа" }}{{ end -}}
auth:
  local: {{ .Values.auth.local }}
centrifuge:
  api_url: http://centrifugo:8000
  channel: common
sso:
  enabled: {{ .Values.sso.enabled }}
{{- with .Values.sso }}
{{- if .enabled }}
{{- $public := required "sso.issuer: нужен адрес realm, например https://sso.example.com/realms/aga" .issuer | trimSuffix "/" }}
{{- $internal := .internalIssuer | default $public | trimSuffix "/" }}
  jwks_url: {{ $internal }}/protocol/openid-connect/certs
  authorize_url: {{ $public }}/protocol/openid-connect/auth
  token_url: {{ $internal }}/protocol/openid-connect/token
  end_session_url: {{ $public }}/protocol/openid-connect/logout
  client_id: {{ .clientId | quote }}
{{- if .syncUsers }}
  users_url: {{ $internal | replace "/realms/" "/admin/realms/" }}/users
{{- end }}
{{- end }}
{{- end }}
{{- end -}}

{{/* Окружение, общее у ядра и рантайма: один бинарь, одна БД, одни станции. */}}
{{- define "aga.env" -}}
- name: AGA_CONFIG_PATH
  value: /etc/aga/roles.yaml
- name: AGA_DB_PATH
  value: /var/lib/aga/trace.db
# git-репозитории проектов — рядом с БД, на том же PVC.
- name: AGA_GIT_ROOT
  value: /var/lib/aga/git
- name: AGA_K8S_NAMESPACE
  value: {{ .Release.Namespace }}
- name: AGA_K8S_KUBECTL
  value: kubectl
# kubeconfig из ConfigMap aga-kubeconfig (15-kubeconfig.yaml): токен своего SA через
# tokenFile, namespace aga.
- name: KUBECONFIG
  value: /etc/aga/kube/kubeconfig
# Зона публикаций приложений: ядро открывает их по хосту запроса, рантайм
# составляет ссылки.
- name: AGA_APPS_URL
  value: {{ .Values.apps.url | quote }}
- name: RUST_LOG
  value: {{ .Values.logLevel | quote }}
- name: AGA_MAX_THREAD_DEPTH
  value: {{ .Values.threads.maxDepth | quote }}
- name: AGA_MAX_THREAD_MESSAGES
  value: {{ .Values.threads.maxMessages | quote }}
{{ include "aga.secretEnv" (dict "root" . "name" "AGA_CENTRIFUGO_API_KEY" "key" "centrifugo-api-key") }}
{{ include "aga.secretEnv" (dict "root" . "name" "AGA_CENTRIFUGO_SECRET" "key" "centrifugo-secret") }}
{{- if .Values.sso.enabled }}
{{ include "aga.secretEnv" (dict "root" . "name" "AGA_SSO_CLIENT_SECRET" "key" "sso-client-secret") }}
{{- end }}
{{- end -}}

{{/* Тома, общие у ядра и рантайма. */}}
{{- define "aga.volumeMounts" -}}
- name: config
  mountPath: /etc/aga/roles.yaml
  subPath: roles.yaml
  readOnly: true
- name: data
  mountPath: /var/lib/aga
- name: kubeconfig
  mountPath: /etc/aga/kube
  readOnly: true
{{- end -}}
{{- define "aga.volumes" -}}
- name: config
  configMap:
    name: aga-config
- name: data
  persistentVolumeClaim:
    claimName: aga-data
- name: kubeconfig
  configMap:
    name: aga-kubeconfig
{{- end -}}

{{/* Где запускать под: dict "root" $ "at" .Values (или .Values.stations). */}}
{{- define "aga.placement" -}}
{{- with .root.Values.images.pullSecrets }}
imagePullSecrets: {{- toYaml . | nindent 2 }}
{{- end }}
{{- with .at.nodeSelector }}
nodeSelector: {{- toYaml . | nindent 2 }}
{{- end }}
{{- with .at.tolerations }}
tolerations: {{- toYaml . | nindent 2 }}
{{- end }}
{{- end -}}

{{- define "aga.storageClass" -}}
{{- with .Values.persistence.storageClass }}
storageClassName: {{ . }}
{{- end }}
{{- end -}}

{{/* Аннотации ingress'а: dict "own" (dict …) "ingress" .Values.ingress. Заданные в values
важнее. Аннотации nginx другим контроллерам не мешают. */}}
{{- define "aga.ingressAnnotations" -}}
{{- $issuer := dict -}}
{{- if and .ingress.tls.enabled .ingress.tls.clusterIssuer -}}
{{- $issuer = dict "cert-manager.io/cluster-issuer" .ingress.tls.clusterIssuer -}}
{{- end -}}
{{- toYaml (merge (dict) .ingress.annotations $issuer .own) -}}
{{- end -}}
