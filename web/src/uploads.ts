import { useEffect, useState } from "preact/hooks";
import { api, contentUrl, type Media, requestHeaders, responseError, thumbnailUrl } from "./api";
import { bytes } from "./format";

export interface Upload {
  id: number;
  name: string;
  state: "waiting" | "sending" | "checking" | "done" | "failed";
  progress: number;
  error?: string;
  /** The server stored the file as H.264 because the original does not play. */
  converted?: boolean;
}

interface Job extends Upload {
  file: File;
  cancel?: () => void;
}

// Uploads continue while the user visits other pages, so they live here and
// not in a component.
let jobs: Job[] = [];
let nextId = 1;
let completed = 0;
let running = false;
let limitRequest: AbortController | undefined;
const listeners = new Set<() => void>();
const publish = () => listeners.forEach((listener) => listener());

function change(job: Job, values: Partial<Job>): void {
  if (!jobs.includes(job)) return;
  Object.assign(job, values);
  jobs = [...jobs];
  publish();
}

export function useUploads(onFinished: () => void): Upload[] {
  const [list, setList] = useState<Upload[]>(jobs);
  useEffect(() => {
    let done = completed;
    const listener = () => {
      setList(jobs);
      if (done !== completed) onFinished();
      done = completed;
    };
    listeners.add(listener);
    return () => void listeners.delete(listener);
  }, []);
  return list;
}

export function addUploads(files: Iterable<File>): number[] {
  const added = Array.from(files, (file): Job => ({ id: nextId++, name: file.name, file, state: "waiting", progress: 0 }));
  jobs = jobs.concat(added);
  publish();
  void run();
  return added.map((j) => j.id);
}

export function retryUpload(id: number): void {
  const job = jobs.find((j) => j.id === id && j.state === "failed");
  if (!job) return;
  change(job, { state: "waiting", progress: 0, error: undefined });
  void run();
}

export function dismissUpload(id: number): void {
  jobs.find((j) => j.id === id)?.cancel?.();
  jobs = jobs.filter((j) => j.id !== id);
  publish();
}

/** A queue belongs to the session that selected these local files. */
export function clearUploads(): void {
  limitRequest?.abort();
  const previous = jobs;
  jobs = [];
  previous.forEach((job) => job.cancel?.());
  publish();
}

export const uploadsActive = () => jobs.some((j) => j.state !== "done" && j.state !== "failed");

/** One at a time: parallel uploads would only compete for the same link. */
async function run(): Promise<void> {
  if (running) return;
  running = true;
  let limit: number | undefined;
  for (let job; (job = jobs.find((j) => j.state === "waiting")); ) {
    const current = job;
    try {
      // Check one limit for the queue before allocating a decoder or handing
      // a possibly very large file to XMLHttpRequest.
      if (limit === undefined) {
        const controller = new AbortController();
        limitRequest = controller;
        const timer = setTimeout(() => controller.abort(), 15_000);
        try {
          const overview = await api.overview(controller.signal);
          if (!jobs.includes(current)) continue;
          limit = overview.max_upload_bytes;
        } finally {
          clearTimeout(timer);
          limitRequest = undefined;
        }
      }
      if (current.file.size > limit) {
        throw new Error(`The upload limit is ${bytes(limit)}. Choose a smaller file.`);
      }
      let thumbnail = await makeThumbnail(current.file).catch(() => null);
      if (!jobs.includes(current)) continue;
      const media = await send(current);
      if (!jobs.includes(current)) continue;
      // When the browser could not decode the original, try the converted
      // stream with a range request, without fetching a second complete copy.
      if (!thumbnail && media.converted) thumbnail = await makeThumbnail(contentUrl(media.id)).catch(() => null);
      if (!jobs.includes(current)) continue;
      if (thumbnail) {
        const controller = new AbortController();
        current.cancel = () => controller.abort();
        const timeout = setTimeout(current.cancel, 15_000);
        const result = await fetch(thumbnailUrl(media.id), {
          method: "PUT", headers: requestHeaders, body: thumbnail, signal: controller.signal,
        }).catch(() => null).finally(() => clearTimeout(timeout));
        if (!jobs.includes(current)) continue;
        if (result?.status === 401) throw responseError(result.status, await result.text());
      }
      completed++;
      change(current, { state: "done", progress: 1, converted: media.converted, cancel: undefined });
      setTimeout(() => dismissUpload(current.id), 4000);
    } catch (e) {
      if (jobs.includes(current)) change(current, { state: "failed", error: (e as Error).message, cancel: undefined });
    }
  }
  running = false;
}

// fetch() cannot report upload progress.
function send(job: Job): Promise<Media & { converted?: boolean }> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/media?name=${encodeURIComponent(job.name)}`);
    for (const [name, value] of Object.entries(requestHeaders)) xhr.setRequestHeader(name, value);
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable && e.total > 0) change(job, { progress: e.loaded / e.total });
    };
    xhr.upload.onload = () => change(job, { state: "checking" });
    xhr.onload = () => {
      if (!jobs.includes(job)) return reject(new Error("Cancelled"));
      if (xhr.status !== 201) return reject(responseError(xhr.status, xhr.responseText));
      try {
        const media = JSON.parse(xhr.responseText);
        if (Number.isSafeInteger(media?.id) && media.id > 0) return resolve(media);
      } catch {
        // A proxy can replace even a successful response with HTML.
      }
      reject(new Error("The server did not confirm the upload. Check the library before retrying."));
    };
    xhr.onerror = () => reject(new Error("The connection was lost. Check your connection and retry."));
    xhr.onabort = () => reject(new Error("Cancelled"));
    change(job, { state: "sending", cancel: () => xhr.abort() });
    xhr.send(job.file);
  });
}

// Sharp on the wall. A detailed picture gets a smaller preview, because the
// server refuses more than 256 KB.
const THUMB_SIZES = [960, 640, 480];
const MAX_THUMB_BYTES = 256 * 1024;

async function makeThumbnail(file: File | string): Promise<Blob | null> {
  const url = typeof file === "string" ? file : URL.createObjectURL(file);
  let video: HTMLVideoElement | undefined;
  try {
    let source: HTMLImageElement | HTMLVideoElement;
    let size: [number, number];
    if (typeof file !== "string" && file.type.startsWith("image/")) {
      const image = new Image();
      image.src = url;
      await image.decode();
      source = image;
      size = [image.naturalWidth, image.naturalHeight];
    } else {
      video = document.createElement("video");
      video.muted = true;
      video.preload = "metadata";
      await once(video, "loadedmetadata", (v) => (v.src = url));
      await once(video, "seeked", (v) => (v.currentTime = Math.min(1, v.duration / 3)));
      source = video;
      size = [video.videoWidth, video.videoHeight];
    }
    const canvas = document.createElement("canvas");
    let preview: Blob | null = null;
    for (const longest of THUMB_SIZES) {
      const scale = Math.min(1, longest / Math.max(...size));
      canvas.width = Math.max(1, Math.round(size[0] * scale));
      canvas.height = Math.max(1, Math.round(size[1] * scale));
      canvas.getContext("2d")!.drawImage(source, 0, 0, canvas.width, canvas.height);
      preview = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.8));
      if (preview && preview.size <= MAX_THUMB_BYTES) break;
    }
    return preview;
  } finally {
    if (video) {
      video.removeAttribute("src");
      video.load();
    }
    if (typeof file !== "string") URL.revokeObjectURL(url);
  }
}

function once(target: HTMLVideoElement, event: string, start: (video: HTMLVideoElement) => void): Promise<void> {
  const controller = new AbortController();
  const options = { signal: controller.signal };
  let timer: ReturnType<typeof setTimeout>;
  return new Promise<void>((resolve, reject) => {
    timer = setTimeout(() => reject(new Error("timeout")), 8000);
    target.addEventListener(event, () => resolve(), options);
    target.addEventListener("error", () => reject(new Error("unsupported")), options);
    start(target);
  }).finally(() => {
    clearTimeout(timer);
    controller.abort();
  });
}
