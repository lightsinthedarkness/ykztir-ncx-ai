import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Background, Controls, MiniMap, ReactFlow, useNodesState } from "@xyflow/react";
import type { ColorMode, Connection, Edge, Node } from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import type {
  WorkflowEdgeDto,
  WorkflowGraphDto,
  WorkflowNodeDto,
  WorkflowNodeStatus,
} from "../../lib/api/types";
import { nextUniqueEdgeId, NODE_KIND_LABEL } from "./workflow-templates";
import styles from "./WorkflowsPage.module.css";

interface WorkflowCanvasProps {
  graph: WorkflowGraphDto;
  selectedNodeId: string | null;
  nodeStatuses: Record<string, WorkflowNodeStatus>;
  onSelectNode: (nodeId: string | null) => void;
  onChangeGraph: (next: WorkflowGraphDto) => void;
}

function statusClass(status: WorkflowNodeStatus | undefined): string {
  const base = styles.nodeBox ?? "";
  if (status === "completed") {
    return base + " " + (styles.nodeCompleted ?? "");
  }
  if (status === "waiting_approval") {
    return base + " " + (styles.nodeWaiting ?? "");
  }
  if (status === "failed") {
    return base + " " + (styles.nodeFailed ?? "");
  }
  if (status === "skipped") {
    return base + " " + (styles.nodeSkipped ?? "");
  }
  return base;
}

function toFlowNodes(
  nodes: WorkflowNodeDto[],
  selectedNodeId: string | null,
  nodeStatuses: Record<string, WorkflowNodeStatus>,
): Node[] {
  return nodes.map((n) => {
    const st = nodeStatuses[n.id];
    return {
      id: n.id,
      position: { x: n.position.x, y: n.position.y },
      selected: n.id === selectedNodeId,
      data: {
        label: (
          <div className={statusClass(st)}>
            <span className={styles.nodeTitle}>{n.label}</span>
            <span className={styles.nodeKind}>
              {NODE_KIND_LABEL[n.kind]}
              {st !== undefined ? " · " + st : ""}
            </span>
          </div>
        ),
      },
    };
  });
}

function toFlowEdges(edges: WorkflowEdgeDto[]): Edge[] {
  return edges.map((e) => {
    const base: Edge = {
      id: e.id,
      source: e.source,
      target: e.target,
    };
    if (e.condition_branch !== "always") {
      base.label = e.condition_branch;
    }
    if (e.condition_branch === "on_error" && styles.edgeOnError !== undefined) {
      base.className = styles.edgeOnError;
    }
    return base;
  });
}

function readDocumentColorMode(): ColorMode {
  if (typeof document === "undefined") {
    return "light";
  }
  return document.documentElement.dataset.theme === "dark" ? "dark" : "light";
}

export function WorkflowCanvas({
  graph,
  selectedNodeId,
  nodeStatuses,
  onSelectNode,
  onChangeGraph,
}: WorkflowCanvasProps) {
  const edgeSeqRef = useRef(0);
  const [colorMode, setColorMode] = useState<ColorMode>(readDocumentColorMode);
  useEffect(() => {
    if (typeof document === "undefined" || typeof MutationObserver === "undefined") {
      return;
    }
    const observer = new MutationObserver(() => {
      setColorMode(readDocumentColorMode());
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);

  const [flowNodes, setFlowNodes, handleNodesChange] = useNodesState<Node>(
    toFlowNodes(graph.nodes, selectedNodeId, nodeStatuses),
  );
  useEffect(() => {
    setFlowNodes(toFlowNodes(graph.nodes, selectedNodeId, nodeStatuses));
  }, [graph.nodes, nodeStatuses, selectedNodeId, setFlowNodes]);

  const flowEdges = useMemo(() => toFlowEdges(graph.edges), [graph.edges]);

  const handleNodeDragStop = useCallback(
    (_event: unknown, dragged: Node) => {
      onChangeGraph({
        nodes: graph.nodes.map((n) =>
          n.id === dragged.id
            ? {
                ...n,
                position: { x: Math.round(dragged.position.x), y: Math.round(dragged.position.y) },
              }
            : n,
        ),
        edges: graph.edges,
      });
    },
    [graph.edges, graph.nodes, onChangeGraph],
  );

  const handleNodesDelete = useCallback(
    (deleted: Node[]) => {
      const removed = new Set(deleted.map((n) => n.id));
      onChangeGraph({
        nodes: graph.nodes.filter((n) => !removed.has(n.id)),
        edges: graph.edges.filter((e) => !removed.has(e.source) && !removed.has(e.target)),
      });
    },
    [graph.edges, graph.nodes, onChangeGraph],
  );

  const handleEdgesDelete = useCallback(
    (deleted: Edge[]) => {
      const removed = new Set(deleted.map((e) => e.id));
      onChangeGraph({
        nodes: graph.nodes,
        edges: graph.edges.filter((e) => !removed.has(e.id)),
      });
    },
    [graph.edges, graph.nodes, onChangeGraph],
  );

  const handleConnect = useCallback(
    (connection: Connection) => {
      if (!connection.source || !connection.target || connection.source === connection.target) {
        return;
      }
      const exists = graph.edges.some(
        (e) =>
          e.source === connection.source &&
          e.target === connection.target &&
          e.condition_branch === "always",
      );
      if (exists) {
        return;
      }
      const existingEdgeIds = new Set(graph.edges.map((e) => e.id));
      const nextEdge: WorkflowEdgeDto = {
        id: nextUniqueEdgeId(existingEdgeIds, edgeSeqRef),
        source: connection.source,
        target: connection.target,
        condition_branch: "always",
      };
      onChangeGraph({ nodes: graph.nodes, edges: [...graph.edges, nextEdge] });
    },
    [graph.edges, graph.nodes, onChangeGraph],
  );

  return (
    <div className={styles.canvasWrap} role="region" aria-label="Canvas Visual Workflow">
      <ReactFlow
        nodes={flowNodes}
        edges={flowEdges}
        forceColorMode={colorMode}
        onNodesChange={handleNodesChange}
        onNodeDragStop={handleNodeDragStop}
        onNodesDelete={handleNodesDelete}
        onEdgesDelete={handleEdgesDelete}
        onConnect={handleConnect}
        onNodeClick={(_event, node) => onSelectNode(node.id)}
        onPaneClick={() => onSelectNode(null)}
        fitView
        proOptions={{ hideAttribution: true }}
      >
        <Background />
        <Controls />
        {graph.nodes.length > 6 ? <MiniMap /> : null}
      </ReactFlow>
    </div>
  );
}
