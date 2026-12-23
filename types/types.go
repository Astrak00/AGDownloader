package types

import (
	"fmt"
	"slices"
	"strings"
)

const (
	Domain     = "aulaglobal.uc3m.es"
	Webservice = "/webservice/rest/server.php"
	Service    = "aulaglobal_mobile"
	TokenFile  = "aulaglobal-token"
)

type ProgramArgs struct {
	Language           int
	UserToken          string
	DirPath            string
	MaxGoroutines      int
	CoursesList        []string
	WebUI              bool
	Timeline           bool
	IncludedExtensions []string
	ExcludedExtensions []string
	Force              bool
	CounterMB          bool // Show the progress by the amount of data instead of by the number of files
}

// Check if all the arguments are assigned
func (p ProgramArgs) CheckAllAsigned() bool {
	if p.Language == 0 || p.UserToken == "" || p.DirPath == "" || p.MaxGoroutines == 0 {
		return false
	}
	return true
}

type File struct {
	FileName     string
	FileURL      string
	ModuleName   string // Name of the resource that contains the file
	Size         int64  // Size in bytes, 0 if AulaGlobal does not know it
	TimeModified int64  // Unix time of the last modification in AulaGlobal
}

type Course struct {
	Name string
	ID   string
}

// Define a named type for a slice of Course
type Courses []Course

// SortByName sorts the courses alphabetically
func (cl Courses) SortByName() {
	slices.SortStableFunc(cl, func(a, b Course) int { return strings.Compare(a.Name, b.Name) })
}

// MakeNamesUnique adds the ID to the courses that share their name (e.g. the same subject in different years),
// as the name identifies the course when selecting it and is the folder where its files are saved
func (cl Courses) MakeNamesUnique() {
	repetitions := make(map[string]int, len(cl))
	for _, course := range cl {
		repetitions[course.Name]++
	}
	for i, course := range cl {
		if repetitions[course.Name] > 1 {
			cl[i].Name = fmt.Sprintf("%s (%s)", course.Name, course.ID)
		}
	}
}

// Map the courses to obtain a []string with the names of the courses
func (c Courses) GetCoursesName() []string {
	coursesNames := make([]string, len(c))
	for i, course := range c {
		coursesNames[i] = course.Name
	}
	return coursesNames
}

type FileStore struct {
	FileName     string
	FileURL      string
	Dir          string
	ModuleName   string
	Size         int64
	TimeModified int64
	Content      []byte // Content of the files created by the program, that are not downloaded
}

type UserInfo struct {
	FullName string
	UserID   string
}

type FileIncludeExcludeMap map[string]struct{}
