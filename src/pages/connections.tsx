import {
  DeleteForeverRounded,
  TableChartRounded,
  TableRowsRounded,
  ViewColumnRounded,
} from '@mui/icons-material'
import {
  Box,
  Button,
  ButtonGroup,
  Fab,
  IconButton,
  MenuItem,
  Tooltip,
  Zoom,
} from '@mui/material'
import { useLockFn } from 'ahooks'
import { useLocalStorage } from '@/hooks/use-local-storage'
import { useCallback, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { closeAllConnections } from 'tauri-plugin-mihomo-api'

import {
  BaseEmpty,
  BasePage,
  BaseSearchBox,
  BaseStyledSelect,
} from '@/components/base'
import { VirtualList } from '@/components/base/virtual-list'
import {
  ConnectionDetail,
  ConnectionDetailRef,
} from '@/components/connection/connection-detail'
import { ConnectionFilterBox } from '@/components/connection/connection-filter-box'
import { VisibleConnectionRowItem } from '@/components/connection/connection-row-item'
import { getConnectionStartTime } from '@/components/connection/connection-row-view'
import type { ConnectionRuleKind } from '@/components/connection/connection-rule'
import { ConnectionTable } from '@/components/connection/connection-table'
import { ConnectionsTrafficSummary } from '@/components/connection/connections-traffic-summary'
import { useConnectionData } from '@/hooks/use-connection-data'
import { useConnectionSetting } from '@/hooks/use-connection-setting'
import { usePageSearch } from '@/hooks/use-page-search'
import { useVisibility } from '@/hooks/use-visibility'
import { mutate } from '@/services/mutate'
import {
  type ConnectionFilter,
  createConnectionFilterMatcher,
} from '@/utils/connection-filter'

type OrderFunc = (list: IConnectionsItem[]) => IConnectionsItem[]

const ORDER_OPTIONS = [
  {
    id: 'default',
    labelKey: 'connections.components.order.default',
    fn: (list: IConnectionsItem[]) =>
      list
        .map((item) => ({ item, startTime: getConnectionStartTime(item) }))
        .sort((a, b) => b.startTime - a.startTime)
        .map(({ item }) => item),
  },
  {
    id: 'uploadSpeed',
    labelKey: 'connections.components.order.uploadSpeed',
    fn: (list: IConnectionsItem[]) =>
      list.sort((a, b) => (b.curUpload ?? 0) - (a.curUpload ?? 0)),
  },
  {
    id: 'downloadSpeed',
    labelKey: 'connections.components.order.downloadSpeed',
    fn: (list: IConnectionsItem[]) =>
      list.sort((a, b) => (b.curDownload ?? 0) - (a.curDownload ?? 0)),
  },
] as const

type OrderKey = (typeof ORDER_OPTIONS)[number]['id']

type NetworkFilter = 'all' | 'tcp' | 'udp'

let savedNetworkFilter: NetworkFilter = 'all'

const orderFunctionMap = ORDER_OPTIONS.reduce<Record<OrderKey, OrderFunc>>(
  (acc, option) => {
    acc[option.id] = option.fn
    return acc
  },
  {} as Record<OrderKey, OrderFunc>,
)

const EMPTY_CONNECTIONS: IConnectionsItem[] = []
const EMPTY_CONNECTION_FILTERS: ConnectionFilter[] = []
const parseConnectionFilters = (value: string): ConnectionFilter[] => {
  try {
    const parsed = JSON.parse(value)
    if (Array.isArray(parsed)) {
      return parsed.filter(
        (item): item is ConnectionFilter =>
          typeof item?.field === 'string' && typeof item?.value === 'string',
      )
    }
  } catch (error) {
    console.warn('Failed to parse connections-filters', error)
  }
  return []
}

const ConnectionsPage = () => {
  const { t } = useTranslation()
  const pageVisible = useVisibility()
  const { searchState, match, onSearch } = usePageSearch('connections')
  const hasSearch = searchState.text.trim().length > 0
  const [curOrderOpt, setCurOrderOpt] = useState<OrderKey>('default')
  const [networkFilter, setNetworkFilter] =
    useState<NetworkFilter>(savedNetworkFilter)
  const hasFilter = networkFilter !== 'all'
  const [connectionsType, setConnectionsType] = useState<'active' | 'closed'>(
    'active',
  )

  const {
    response: { data: connections },
    clearClosedConnections,
  } = useConnectionData({ enabled: pageVisible })

  const [setting, setSetting] = useConnectionSetting()

  const isTableLayout = setting.layout === 'table'

  const [isColumnManagerOpen, setIsColumnManagerOpen] = useState(false)

  const [connectionFilters, setConnectionFilters] = useLocalStorage<
    ConnectionFilter[]
  >('connections-filters', EMPTY_CONNECTION_FILTERS, parseConnectionFilters)

  const selectedConnections =
    connectionsType === 'active'
      ? (connections?.activeConnections ?? EMPTY_CONNECTIONS)
      : (connections?.closedConnections ?? EMPTY_CONNECTIONS)

  const connectionFilterMatcher = useMemo(
    () => createConnectionFilterMatcher(connectionFilters),
    [connectionFilters],
  )

  const filterConn = useMemo(() => {
    const orderFunc = orderFunctionMap[curOrderOpt]
    const hasFilters = connectionFilters.length > 0

    if (!hasSearch && !hasFilters && !hasFilter) {
      return orderFunc([...selectedConnections])
    }

    const matchConns = selectedConnections.filter((conn) => {
      if (!connectionFilterMatcher(conn)) return false
      const { host, destinationIP, process, network } = conn.metadata
      if (networkFilter !== 'all' && network !== networkFilter) return false
      if (!hasSearch) return true
      return (
        match(host || '') ||
        match(destinationIP || '') ||
        match(process || '') ||
        conn.chains.some(match)
      )
    })

    return orderFunc ? orderFunc(matchConns) : matchConns
  }, [
    selectedConnections,
    hasSearch,
    connectionFilters.length,
    connectionFilterMatcher,
    hasFilter,
    networkFilter,
    match,
    curOrderOpt,
  ])

  const detailRef = useRef<ConnectionDetailRef>(null!)
  const filterConnRef = useRef(filterConn)
  filterConnRef.current = filterConn
  const connectionsTypeRef = useRef(connectionsType)
  connectionsTypeRef.current = connectionsType

  const selectConnectionsType = useCallback(
    (type: 'active' | 'closed') => {
      if (type === connectionsType) return
      detailRef.current?.close()
      setIsColumnManagerOpen(false)
      setConnectionsType(type)
    },
    [connectionsType],
  )

  const showDetailById = useCallback(
    (id: string, preferredKind: ConnectionRuleKind = 'domain') => {
      const connection = filterConnRef.current.find((item) => item.id === id)
      if (connection) {
        detailRef.current?.open(
          connection,
          connectionsTypeRef.current === 'closed',
          preferredKind,
        )
      }
    },
    [],
  )

  const onCloseAll = useLockFn(() =>
    mutate(() => closeAllConnections(), {
      id: 'close-all-connections',
      errorNotice: false,
    }),
  )

  const hasTableData = filterConn.length > 0

  return (
    <BasePage
      full
      title={
        <span style={{ whiteSpace: 'nowrap' }}>
          {t('connections.page.title')}
        </span>
      }
      contentStyle={{
        height: '100%',
        display: 'flex',
        flexDirection: 'column',
        overflow: 'hidden',
        borderRadius: '8px',
        minHeight: 0,
      }}
      header={
        <Box sx={{ display: 'flex', alignItems: 'center', gap: 2 }}>
          <ConnectionsTrafficSummary enabled={pageVisible} />
          <IconButton
            color="inherit"
            size="small"
            onClick={() =>
              setSetting((o) =>
                o?.layout !== 'table'
                  ? { ...o, layout: 'table' }
                  : { ...o, layout: 'list' },
              )
            }
          >
            {isTableLayout ? (
              <TableRowsRounded titleAccess={t('shared.actions.listView')} />
            ) : (
              <TableChartRounded titleAccess={t('shared.actions.tableView')} />
            )}
          </IconButton>
          <Button size="small" variant="contained" onClick={onCloseAll}>
            <span style={{ whiteSpace: 'nowrap' }}>
              {t('shared.actions.closeAll')}
            </span>
          </Button>
        </Box>
      }
    >
      <Box
        sx={{
          pt: 1,
          mb: 0.5,
          mx: '10px',
          minHeight: '36px',
          display: 'flex',
          alignItems: 'center',
          gap: 1,
          userSelect: 'text',
          position: 'sticky',
          top: 0,
          zIndex: 2,
        }}
      >
        <ButtonGroup sx={{ mr: 1, flexBasis: 'content' }}>
          <Button
            size="small"
            variant={connectionsType === 'active' ? 'contained' : 'outlined'}
            onClick={() => selectConnectionsType('active')}
          >
            {t('connections.components.actions.active')}{' '}
            {connections?.activeConnections.length}
          </Button>
          <Button
            size="small"
            variant={connectionsType === 'closed' ? 'contained' : 'outlined'}
            onClick={() => selectConnectionsType('closed')}
          >
            {t('connections.components.actions.closed')}{' '}
            {connections?.closedConnections.length}
          </Button>
        </ButtonGroup>
        {!isTableLayout && (
          <BaseStyledSelect
            value={curOrderOpt}
            onChange={(e) => setCurOrderOpt(e.target.value as OrderKey)}
          >
            {ORDER_OPTIONS.map((option) => (
              <MenuItem key={option.id} value={option.id}>
                <span style={{ fontSize: 14 }}>{t(option.labelKey)}</span>
              </MenuItem>
            ))}
          </BaseStyledSelect>
        )}
        <BaseStyledSelect
          style={{ width: 80 }}
          value={networkFilter}
          onChange={(e) => {
            savedNetworkFilter = e.target.value as NetworkFilter
            setNetworkFilter(savedNetworkFilter)
          }}
        >
          <MenuItem value="all">
            <span style={{ fontSize: 14 }}>All</span>
          </MenuItem>
          <MenuItem value="tcp">
            <span style={{ fontSize: 14 }}>TCP</span>
          </MenuItem>
          <MenuItem value="udp">
            <span style={{ fontSize: 14 }}>UDP</span>
          </MenuItem>
        </BaseStyledSelect>
        <Box
          sx={{
            flex: 1,
            display: 'flex',
            alignItems: 'center',
            gap: 1,
            minWidth: 0,
          }}
        >
          <ConnectionFilterBox
            connections={selectedConnections}
            filters={connectionFilters}
            onChange={setConnectionFilters}
          />
          <Box sx={{ flex: 1, minWidth: 0 }}>
            <BaseSearchBox
              defaultValue={searchState.text}
              searchState={searchState}
              onSearch={onSearch}
            />
          </Box>
        </Box>
        {isTableLayout && hasTableData && (
          <Tooltip title={t('connections.components.columnManager.title')}>
            <IconButton
              size="small"
              aria-label={t('connections.components.columnManager.title')}
              onClick={() => setIsColumnManagerOpen(true)}
              sx={{ flex: '0 0 auto' }}
            >
              <ViewColumnRounded fontSize="small" />
            </IconButton>
          </Tooltip>
        )}
      </Box>

      {!hasTableData ? (
        <BaseEmpty />
      ) : isTableLayout ? (
        <ConnectionTable
          connections={filterConn}
          onShowDetail={showDetailById}
          columnManagerOpen={isColumnManagerOpen}
          onCloseColumnManager={() => setIsColumnManagerOpen(false)}
        />
      ) : (
        <VirtualList
          key={connectionsType}
          count={filterConn.length}
          estimateSize={56}
          renderItem={(i) => (
            <VisibleConnectionRowItem
              connection={filterConn[i]}
              closed={connectionsType === 'closed'}
              onShowDetail={showDetailById}
            />
          )}
          style={{
            flex: 1,
            borderRadius: '8px',
            WebkitOverflowScrolling: 'touch',
            overscrollBehavior: 'contain',
          }}
        />
      )}
      <ConnectionDetail ref={detailRef} />
      <Zoom
        in={connectionsType === 'closed' && filterConn.length > 0}
        unmountOnExit
      >
        <Fab
          size="medium"
          variant="extended"
          sx={{
            position: 'absolute',
            right: 16,
            bottom: isTableLayout ? 70 : 16,
          }}
          color="primary"
          onClick={() => clearClosedConnections()}
        >
          <DeleteForeverRounded sx={{ mr: 1 }} fontSize="small" />
          {t('shared.actions.clear')}
        </Fab>
      </Zoom>
    </BasePage>
  )
}

export default ConnectionsPage
