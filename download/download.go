package download

import (
	"bytes"
	"cmp"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	errorlog "github.com/Astrak00/AGDownloader/errorlog"
	types "github.com/Astrak00/AGDownloader/types"
	"github.com/fatih/color"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

const (
	maxRetries        = 3
	refreshInterval   = 200 * time.Millisecond
	barWidth          = 30
	minTimeToEstimate = 3 * time.Second
	maxShownErrors    = 5
	bytesPerMB        = 1e6
	bytesPerGB        = 1e9
	smallFilesShare   = 4       // One of each of these workers starts with the smallest files
	partialSuffix     = ".part" // Extension of the files that are being downloaded
)

// initialBackoff is the time before the first retry. It is doubled on each of the following ones
var initialBackoff = 1 * time.Second

// permanentError is an error that will happen again if the download is retried
type permanentError struct{ error }

func (e permanentError) Unwrap() error { return e.error }

type model struct {
	totalFiles      int
	completedFiles  int
	totalBytes      int64
	downloadedBytes *atomic.Int64 // updated by the downloads
	startTime       time.Time
	currentFile     string
	errs            []string
	cancelled       bool
	done            bool // all the downloads have finished
	errorLogger     *errorlog.ErrorLogger
	counterMB       bool
}

func (m model) Init() tea.Cmd {
	return refresh()
}

// refresh updates the downloaded bytes periodically, as big files take a long time to complete
func refresh() tea.Cmd {
	return tea.Tick(refreshInterval, func(time.Time) tea.Msg { return refreshMsg{} })
}

func (m model) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {
	case refreshMsg:
		return m, refresh()

	case progressMsg:
		m.completedFiles++
		m.currentFile = msg.fileName
		return m, nil

	case errorMsg:
		m.errs = append(m.errs, fmt.Sprintf("Error downloading %s: %v", msg.file.FileName, msg.err))

		// Log error to file
		if m.errorLogger != nil {
			// The token is the last parameter, and must not be saved in the logs
			fileURL, _, _ := strings.Cut(msg.file.FileURL, "&token=")
			m.errorLogger.LogErrorWithDetails(
				errorlog.ErrorTypeDownload,
				fmt.Sprintf("Failed to download file: %s", msg.file.FileName),
				msg.err,
				map[string]string{
					"file":      msg.file.FileName,
					"file_url":  fileURL,
					"file_path": msg.file.Dir,
				},
			)
		}
		return m, nil

	case doneMsg:
		m.done = true
		return m, tea.Quit

	case tea.KeyMsg:
		if msg.String() == "q" || msg.String() == "esc" || msg.String() == "ctrl+c" {
			m.cancelled = true
			return m, tea.Quit
		}
	}

	return m, nil
}

// progress returns the downloaded fraction, between 0 and 1
func (m model) progress() float64 {
	if m.completedFiles == m.totalFiles {
		return 1
	}
	if !m.counterMB || m.totalBytes == 0 {
		return float64(m.completedFiles) / float64(m.totalFiles)
	}
	// The sizes given by AulaGlobal may not be exact, so don't show 100% until all the files are completed
	return min(float64(m.downloadedBytes.Load())/float64(m.totalBytes), 0.999)
}

func (m model) View() string {
	filled := int(m.progress() * barWidth)

	filledBar := lipgloss.NewStyle().
		Foreground(lipgloss.Color("#7D56F4")).
		Render(strings.Repeat("█", filled))

	emptyBar := lipgloss.NewStyle().
		Foreground(lipgloss.Color("#353C49")).
		Render(strings.Repeat(" ", barWidth-filled))

	bar := fmt.Sprintf("%s%s %.1f%%", filledBar, emptyBar, m.progress()*100)

	downloaded := m.downloadedBytes.Load()
	elapsed := time.Since(m.startTime)
	speed := float64(downloaded) / bytesPerMB / max(elapsed.Seconds(), 0.001)
	finished := m.done || m.cancelled
	timeLeft := ""
	if !finished {
		timeLeft = remainingTime(elapsed, downloaded, m.totalBytes)
	}

	data := ""
	if m.counterMB {
		data = formatData(downloaded, m.totalBytes) + ", "
	}

	view := lipgloss.NewStyle().
		Foreground(lipgloss.Color("#FFFFFF")).
		Render(fmt.Sprintf("Downloading files...\n%s\nCompleted: %d/%d (%s%.1f MB/s%s)\n",
			bar, m.completedFiles, m.totalFiles, data, speed, timeLeft))

	if m.currentFile != "" && !finished {
		view += lipgloss.NewStyle().
			Foreground(lipgloss.Color("#FF8C00")).
			Render(fmt.Sprintf("\nCurrent file: %s\n", m.currentFile))
	}
	if len(m.errs) > 0 {
		view += lipgloss.NewStyle().
			Foreground(lipgloss.Color("#FF3333")).
			Render("\nErrors:\n")
		// Showing too many errors would push the progress out of the terminal
		hidden := max(len(m.errs)-maxShownErrors, 0)
		if hidden > 0 {
			view += fmt.Sprintf("- (%d previous errors)\n", hidden)
		}
		for _, e := range m.errs[hidden:] {
			view += fmt.Sprintf("- %s\n", e)
		}
	}
	if !finished {
		view += "\nPress 'q' to quit.\n"
	}
	return view
}

// formatData returns the downloaded data and the total, in MB or GB depending on the size. The total is omitted if AulaGlobal does not know the sizes
func formatData(downloaded int64, total int64) string {
	unit, bytesPerUnit, decimals := "MB", bytesPerMB, 1
	if max(downloaded, total) >= bytesPerGB {
		unit, bytesPerUnit, decimals = "GB", bytesPerGB, 2
	}
	text := fmt.Sprintf("%.*f", decimals, float64(downloaded)/bytesPerUnit)
	if total > 0 {
		text += fmt.Sprintf(" of %.*f", decimals, float64(total)/bytesPerUnit)
	}
	return text + " " + unit
}

// remainingTime estimates the time left from the average speed. It is empty until there is enough data to estimate it
func remainingTime(elapsed time.Duration, downloaded int64, total int64) string {
	if elapsed < minTimeToEstimate || downloaded <= 0 || downloaded >= total {
		return ""
	}
	left := time.Duration(float64(elapsed) * float64(total-downloaded) / float64(downloaded))
	return fmt.Sprintf(", %v left", left.Round(time.Second))
}

type refreshMsg struct{}

type progressMsg struct {
	fileName string
}

// doneMsg is sent when there are no more files to download
type doneMsg struct{}

type errorMsg struct {
	file types.FileStore
	err  error
}

// DownloadFiles orchestrates the file downloads and displays progress using Bubble Tea.
// The files that are already in the directory are skipped, unless force is set.
// Returns the number of files that could not be downloaded
func DownloadFiles(files []types.FileStore, maxGoroutines int, force bool, counterMB bool, errLogger *errorlog.ErrorLogger) int {
	if len(files) == 0 {
		color.Red("No files to download\n")
		return 0
	}

	pending := files
	if !force {
		pending = pendingFiles(files)
		if skipped := len(files) - len(pending); skipped > 0 {
			color.Green("Files already downloaded: %d\n", skipped)
		}
		if len(pending) == 0 {
			color.Green("Everything is up to date\n")
			return 0
		}
	}

	// Start with the biggest files, so the last ones to finish are not a few big ones using a single connection each.
	// Some of the workers start with the smallest ones, or no file would be completed for a long time
	slices.SortStableFunc(pending, func(a, b types.FileStore) int { return cmp.Compare(b.Size, a.Size) })

	m := model{
		totalFiles:      len(pending),
		downloadedBytes: &atomic.Int64{},
		startTime:       time.Now(),
		errorLogger:     errLogger,
		counterMB:       counterMB,
	}
	for _, file := range pending {
		m.totalBytes += file.Size
	}

	// Create the Bubble Tea program
	p := tea.NewProgram(m)

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	finished := make(chan struct{})

	// Start the downloads in the background
	go func() {
		defer close(finished)
		downloadAll(ctx, pending, numWorkers(maxGoroutines, len(pending)), m.downloadedBytes, p.Send)
		p.Send(doneMsg{})
	}()

	finalModel, err := p.Run()
	// Wait for the interrupted downloads to remove their partial files
	cancel()
	<-finished
	if err != nil {
		log.Fatalf("Error: %v\n", err)
	}

	result := finalModel.(model)
	switch {
	case result.cancelled:
		color.Yellow("Download cancelled. Run the program again to continue\n")
	case len(result.errs) > 0:
		color.Yellow("Download finished, but %d of %d files failed\n", len(result.errs), result.totalFiles)
	default:
		color.Green("Download completed successfully \n")
	}
	return len(result.errs)
}

// numWorkers returns the simultaneous downloads to use. Values lower than 1 mean as many as possible
func numWorkers(requested int, files int) int {
	if requested < 1 || requested > types.MaxConnections {
		requested = types.MaxConnections
	}
	return min(requested, files)
}

// downloadAll downloads the files using the given number of workers, sending the result of each one.
// Most of the workers take the first files, and the others the last ones
func downloadAll(ctx context.Context, files []types.FileStore, workers int, downloadedBytes *atomic.Int64, send func(tea.Msg)) {
	var mu sync.Mutex
	next := func(fromEnd bool) (file types.FileStore, ok bool) {
		mu.Lock()
		defer mu.Unlock()
		if len(files) == 0 || ctx.Err() != nil {
			return file, false
		}
		if fromEnd {
			last := len(files) - 1
			file, files = files[last], files[:last]
		} else {
			file, files = files[0], files[1:]
		}
		return file, true
	}

	var wg sync.WaitGroup
	for worker := range workers {
		fromEnd := worker < workers/smallFilesShare
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				file, ok := next(fromEnd)
				if !ok {
					return
				}
				err := downloadFileWithRetry(ctx, file, downloadedBytes)
				if ctx.Err() != nil {
					return
				}
				if err != nil {
					send(errorMsg{file: file, err: err})
				} else {
					send(progressMsg{fileName: file.FileName})
				}
			}
		}()
	}
	wg.Wait()
}

// pendingFiles returns the files that are not in the directory, or have changed in AulaGlobal
func pendingFiles(files []types.FileStore) []types.FileStore {
	pending := make([]types.FileStore, 0, len(files))
	for _, file := range files {
		if !isDownloaded(file) {
			pending = append(pending, file)
		}
	}
	return pending
}

func isDownloaded(file types.FileStore) bool {
	if file.Content != nil {
		saved, err := os.ReadFile(file.Dir)
		return err == nil && bytes.Equal(saved, file.Content)
	}
	info, err := os.Stat(file.Dir)
	// Without a known size, it is not possible to know if the file is complete
	return err == nil && info.Mode().IsRegular() && file.Size > 0 && info.Size() == file.Size &&
		info.ModTime().Unix() >= file.TimeModified
}

// downloadFileWithRetry attempts to download a file with exponential backoff retry logic
func downloadFileWithRetry(ctx context.Context, file types.FileStore, downloadedBytes *atomic.Int64) error {
	backoff := initialBackoff
	for attempt := 0; ; attempt++ {
		err := downloadFile(ctx, file, downloadedBytes)
		var permanent permanentError
		if err == nil || attempt == maxRetries || errors.As(err, &permanent) {
			return err
		}

		select {
		case <-time.After(backoff):
		case <-ctx.Done():
			return ctx.Err()
		}
		backoff *= 2
	}
}

// checkMoodleError detects the errors that Moodle sends as JSON with status 200 instead of the file.
// Returns a reader with the whole body, as a JSON response can also be a legitimate course file
func checkMoodleError(resp *http.Response) (io.Reader, error) {
	if !strings.HasPrefix(resp.Header.Get("Content-Type"), "application/json") {
		return resp.Body, nil
	}
	// Moodle errors are small, there is no need to parse bigger files
	start, err := io.ReadAll(io.LimitReader(resp.Body, 64*1024))
	if err != nil {
		return nil, err
	}
	if err := types.MoodleError(start); err != nil {
		return nil, permanentError{err}
	}
	return io.MultiReader(bytes.NewReader(start), resp.Body), nil
}

// checkStatus returns an error if the response is not successful
func checkStatus(status int) error {
	if status >= 200 && status < 300 {
		return nil
	}
	err := fmt.Errorf("unexpected HTTP status %d", status)
	// Client errors, like a file that does not exist, are not fixed by trying again
	if status >= 400 && status < 500 && status != http.StatusRequestTimeout && status != http.StatusTooManyRequests {
		return permanentError{err}
	}
	return err
}

// countingWriter adds the written bytes to a counter shared between downloads
type countingWriter struct {
	total   *atomic.Int64
	written int64
}

func (c *countingWriter) Write(p []byte) (int, error) {
	c.total.Add(int64(len(p)))
	c.written += int64(len(p))
	return len(p), nil
}

func downloadFile(ctx context.Context, file types.FileStore, downloadedBytes *atomic.Int64) error {
	if file.Content != nil {
		return saveFile(file, bytes.NewReader(file.Content), downloadedBytes)
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, file.FileURL, nil)
	if err != nil {
		return permanentError{errors.New("error downloading the file: invalid URL")}
	}
	resp, err := types.HTTPClient.Do(req)
	if err != nil {
		return fmt.Errorf("error downloading the file: %w", types.HideURL(err))
	}
	defer resp.Body.Close()

	if err := checkStatus(resp.StatusCode); err != nil {
		return fmt.Errorf("error downloading the file: %w", err)
	}
	body, err := checkMoodleError(resp)
	if err != nil {
		return fmt.Errorf("error downloading the file: %w", err)
	}
	return saveFile(file, body, downloadedBytes)
}

// saveFile writes the file with a temporary name until it is complete, so an interrupted
// download never leaves an incomplete file that looks correct
func saveFile(file types.FileStore, body io.Reader, downloadedBytes *atomic.Int64) error {
	if err := os.MkdirAll(filepath.Dir(file.Dir), os.ModePerm); err != nil {
		return permanentError{fmt.Errorf("error creating the directory: %w", err)}
	}
	partialPath := file.Dir + partialSuffix
	out, err := os.Create(partialPath)
	if err != nil {
		return permanentError{fmt.Errorf("error creating the file: %w", err)}
	}

	counter := &countingWriter{total: downloadedBytes}
	_, err = io.Copy(io.MultiWriter(out, counter), body)
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	if err == nil {
		err = os.Rename(partialPath, file.Dir)
	}
	if err != nil {
		os.Remove(partialPath)
		downloadedBytes.Add(-counter.written) // It will be downloaded again from the start
		return fmt.Errorf("error saving the file: %w", err)
	}
	return nil
}
