import { useEffect, useState } from "preact/hooks";
import { type Media, requestHeaders, thumbnailUrl, toError } from "./api";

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
let running = false;
const listeners = new Set<() => void>();
const publish = () => listeners.forEach((listener) => listener());

function change(job: Job, values: Partial<Job>): void {
  Object.assign(job, values);
  jobs = [...jobs];
  publish();
}

export function useUploads(onFinished: () => void): Upload[] {
  const [list, setList] = useState<Upload[]>(jobs);
  useEffect(() => {
    let done = jobs.filter((j) => j.state === "done").length;
    const listener = () => {
      setList(jobs);
      const nowDone = jobs.filter((j) => j.state === "done").length;
      if (nowDone > done) onFinished();
      done = nowDone;
    };
    listeners.add(listener);
    return () => void listeners.delete(listener);
  }, []);
  return list;
}

export function addUploads(files: Iterable<File>): void {
  for (const file of files) {
    jobs = [...jobs, { id: nextId++, name: file.name, file, state: "waiting", progress: 0 }];
  }
  publish();
  void run();
}

export function dismissUpload(id: number): void {
  jobs.find((j) => j.id === id)?.cancel?.();
  jobs = jobs.filter((j) => j.id !== id);
  publish();
}

export const uploadsActive = () => jobs.some((j) => j.state !== "done" && j.state !== "failed");

/** One at a time: parallel uploads would only compete for the same link. */
async function run(): Promise<void> {
  if (running) return;
  running = true;
  for (let job; (job = jobs.find((j) => j.state === "waiting")); ) {
    const current = job;
    try {
      // Read the picture first, while the connection is still idle.
      const thumbnail = await makeThumbnail(current.file).catch(() => null);
      if (!jobs.includes(current)) continue;
      const media = await send(current);
      if (thumbnail) {
        await fetch(thumbnailUrl(media.id), { method: "PUT", headers: requestHeaders, body: thumbnail }).catch(() => {});
      }
      change(current, { state: "done", progress: 1, converted: media.converted });
      setTimeout(() => dismissUpload(current.id), 4000);
    } catch (e) {
      if (jobs.includes(current)) change(current, { state: "failed", error: (e as Error).message });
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
    xhr.upload.onprogress = (e) => change(job, { progress: e.loaded / e.total });
    xhr.upload.onload = () => change(job, { state: "checking" });
    xhr.onload = () =>
      xhr.status === 201 ? resolve(JSON.parse(xhr.responseText)) : reject(toError(xhr.status, xhr.responseText));
    xhr.onerror = () => reject(new Error("The connection was lost. Upload the file again."));
    xhr.onabort = () => reject(new Error("Cancelled"));
    change(job, { state: "sending", cancel: () => xhr.abort() });
    xhr.send(job.file);
  });
}

const THUMB_SIZE = 480;

async function makeThumbnail(file: File): Promise<Blob | null> {
  const url = URL.createObjectURL(file);
  try {
    let source: HTMLImageElement | HTMLVideoElement;
    let size: [number, number];
    if (file.type.startsWith("image/")) {
      const image = new Image();
      image.src = url;
      await image.decode();
      source = image;
      size = [image.naturalWidth, image.naturalHeight];
    } else {
      const video = document.createElement("video");
      video.muted = true;
      video.preload = "auto";
      await once(video, "loadeddata", () => (video.src = url));
      await once(video, "seeked", () => (video.currentTime = Math.min(1, video.duration / 3)));
      source = video;
      size = [video.videoWidth, video.videoHeight];
    }
    const scale = Math.min(1, THUMB_SIZE / Math.max(...size));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(size[0] * scale));
    canvas.height = Math.max(1, Math.round(size[1] * scale));
    canvas.getContext("2d")!.drawImage(source, 0, 0, canvas.width, canvas.height);
    return await new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.8));
  } finally {
    URL.revokeObjectURL(url);
  }
}

function once(target: HTMLVideoElement, event: string, start: () => void): Promise<void> {
  return new Promise((resolve, reject) => {
    setTimeout(() => reject(new Error("timeout")), 8000);
    target.addEventListener(event, () => resolve(), { once: true });
    target.addEventListener("error", () => reject(new Error("unsupported")), { once: true });
    start();
  });
}
