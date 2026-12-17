import { Paper, ThemeProvider } from '@mui/material'
import { Outlet, useNavigate } from 'react-router'
import dayjs from 'dayjs'
import relativeTime from 'dayjs/plugin/relativeTime'
import { useCallback, useEffect, useMemo } from 'react'

import { BaseErrorBoundary } from '@/components/base/base-error-boundary'
import { LayoutSidebar } from '@/components/layout/layout-sidebar'
import { NoticeManager } from '@/components/layout/notice-manager'
import { ServiceMigrationDialog } from '@/components/layout/service-migration-dialog'
import { SysproxyPrivilegeDialog } from '@/components/layout/sysproxy-privilege-dialog'
import {
  WindowControls,
  WindowResizeHandles,
} from '@/components/layout/window-controller'
import { resolveNavigationPath } from '@/config/navigation'
import { resolveModeSurfaces } from '@/config/theme'
import {
  useCustomTheme,
  useLoadingOverlay,
  usePendingFailures,
} from '@/hooks/layout'
import { useI18n } from '@/hooks/use-i18n'
import { useServiceCoreDrift } from '@/hooks/use-service-core-drift'
import { useVerge } from '@/hooks/use-verge'
import { useWindowMaximized } from '@/hooks/use-window-maximized'
import { useEventBus } from '@/services/bus'
import { handleNoticeMessage } from '@/services/notice-handlers'
import { useThemeMode } from '@/services/states'
import getSystem from '@/utils/get-system'

import { preloadPage } from './route-pages'

import 'dayjs/locale/ar'
import 'dayjs/locale/de'
import 'dayjs/locale/es'
import 'dayjs/locale/fa'
import 'dayjs/locale/id'
import 'dayjs/locale/ja'
import 'dayjs/locale/ko'
import 'dayjs/locale/pt'
import 'dayjs/locale/ru'
import 'dayjs/locale/tr'
import 'dayjs/locale/vi'
import 'dayjs/locale/zh-cn'
import 'dayjs/locale/zh-tw'

dayjs.extend(relativeTime)

/**
 * App locale codes that differ from the Day.js bundle names. `dayjs.locale()`
 * keeps the previous locale when the name is unknown, so passing `jp` or
 * `zhtw` silently left relative timestamps in English.
 */
const DAYJS_LOCALE_ALIASES: Record<string, string> = {
  jp: 'ja',
  zh: 'zh-cn',
  zhtw: 'zh-tw',
}

/** Bundles imported above; languages without one (Tatar) fall back to English. */
const DAYJS_LOCALES = new Set([
  'ar',
  'de',
  'en',
  'es',
  'fa',
  'id',
  'ja',
  'ko',
  'pt',
  'ru',
  'tr',
  'vi',
  'zh-cn',
  'zh-tw',
])

const resolveDayjsLocale = (language: string) => {
  const locale = DAYJS_LOCALE_ALIASES[language] ?? language
  return DAYJS_LOCALES.has(locale) ? locale : 'en'
}

const OS = getSystem()
const Layout = () => {
  const mode = useThemeMode()
  const isDark = mode !== 'light'
  const { theme } = useCustomTheme()
  const { verge } = useVerge()
  const { language } = verge ?? {}
  const navCollapsed = verge?.collapse_navbar ?? false
  const { switchLanguage } = useI18n()
  const navigate = useNavigate()
  const themeReady = useMemo(() => Boolean(theme), [theme])
  // macOS always keeps AppKit's traffic lights; the custom frame is Windows/Linux only.
  const showCustomTitlebar =
    OS !== 'macos' && verge?.enable_system_titlebar === false
  const { maximized, fullscreen, setMaximized } =
    useWindowMaximized(showCustomTitlebar)
  const showWindowChrome = showCustomTitlebar && !fullscreen

  const customTitlebar = useMemo(
    () =>
      showWindowChrome ? (
        <div className="the_titlebar">
          <WindowControls maximized={maximized} setMaximized={setMaximized} />
        </div>
      ) : null,
    [showWindowChrome, maximized, setMaximized],
  )

  useLoadingOverlay(themeReady)
  useServiceCoreDrift()

  const handleNotice = useCallback(
    (payload: [string, string]) => {
      const [status, msg] = payload
      try {
        handleNoticeMessage(status, msg, (path, options) => {
          Promise.resolve(navigate(resolveNavigationPath(path), options)).catch(
            console.error,
          )
        })
      } catch (error) {
        console.error('[通知处理] 失败:', error)
      }
    },
    [navigate],
  )

  useEventBus(handleNotice)
  usePendingFailures()

  useEffect(() => {
    if (language) {
      dayjs.locale(resolveDayjsLocale(language))
      void switchLanguage(language)
    }
  }, [language, switchLanguage])

  if (!themeReady) {
    const loadingSurfaces = resolveModeSurfaces(mode)
    return (
      <div
        style={{
          width: '100vw',
          height: '100vh',
          background: loadingSurfaces.loadingBackground,
          transition: 'background 0.2s',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          color: loadingSurfaces.loadingText,
        }}
      ></div>
    )
  }

  return (
    <ThemeProvider theme={theme}>
      {/* 左侧底部窗口控制按钮 */}
      <NoticeManager position={verge?.notice_position} />
      <ServiceMigrationDialog />
      <SysproxyPrivilegeDialog />
      <Paper
        square
        elevation={0}
        className={`${OS} layout${showWindowChrome ? ' layout--custom-frame' : ' layout--native-frame'}${navCollapsed ? ' layout--nav-collapsed' : ''}`}
        style={{
          borderTopLeftRadius: '0px',
          borderTopRightRadius: '0px',
        }}
        onContextMenu={(e) => {
          if (
            OS === 'windows' &&
            !['input', 'textarea'].includes(
              e.currentTarget.tagName.toLowerCase(),
            ) &&
            !e.currentTarget.isContentEditable
          ) {
            e.preventDefault()
          }
        }}
        sx={[
          ({ palette }) => ({ bgcolor: palette.background.paper }),
          OS === 'linux'
            ? {
                borderRadius: '8px',
                width: '100vw',
                height: '100vh',
              }
            : {},
        ]}
      >
        {showWindowChrome && <WindowResizeHandles maximized={maximized} />}

        {/* Custom titlebar - rendered only when the system titlebar is not preferred, memoized for performance */}
        {customTitlebar}

        <div className="layout-content">
          <LayoutSidebar
            isDark={isDark}
            isCollapsed={navCollapsed}
            preloadPage={preloadPage}
          />

          <div className="layout-content__right">
            <div className="the-content">
              <BaseErrorBoundary>
                <Outlet />
              </BaseErrorBoundary>
            </div>
          </div>
        </div>
      </Paper>
    </ThemeProvider>
  )
}

export default Layout
