// Tauri-specific activity commands
import type {
  InterpretedStatement,
  InterpretStatementRequest,
  ParseConfig,
  ParsedStatement,
} from "@/lib/types";
import { invoke, logger } from "./core";

/**
 * Parse a CSV file with the given configuration.
 * Tauri implementation: reads file as ArrayBuffer and invokes parse_statement command.
 */
export const parseStatement = async (file: File, config: ParseConfig): Promise<ParsedStatement> => {
  try {
    const buffer = await file.arrayBuffer();
    const content = Array.from(new Uint8Array(buffer));
    return await invoke<ParsedStatement>("parse_statement", { content, config });
  } catch (err) {
    logger.error("Error parsing CSV file:", err);
    throw err;
  }
};

/**
 * Interprets a statement file with a template's mapping. Reads and writes
 * nothing; review resolves accounts, assets and duplicates.
 * Tauri implementation: sends the file's bytes with the request.
 */
export const interpretStatement = async (
  file: File,
  request: InterpretStatementRequest,
): Promise<InterpretedStatement> => {
  try {
    const buffer = await file.arrayBuffer();
    const content = Array.from(new Uint8Array(buffer));
    return await invoke<InterpretedStatement>("interpret_statement", { content, ...request });
  } catch (err) {
    logger.error("Error interpreting statement.");
    throw err;
  }
};
